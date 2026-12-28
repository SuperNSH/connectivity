use std::{
    collections::HashMap,
    ffi::c_void,
    panic::catch_unwind,
    sync::{
        LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use jni::{
    JNIEnv, JavaVM, NativeMethod,
    objects::{GlobalRef, JClass, JObject, JObjectArray, JString, JValue},
    sys::{jint, jlong},
};
use tokio::sync::mpsc::UnboundedSender;

use super::android_wire;
use crate::{
    backend::{Backend, BackendFuture, PlatformEvent},
    error::{ConnectivityError, ErrorKind},
    types::PlatformSnapshot,
};

const BRIDGE: &str = "dev.supernsh.nsh.ConnectivityBridge";
const WATCH: &str = "(Landroid/content/Context;J)Ldev/supernsh/nsh/ConnectivityBridge;";

static CLASS: Mutex<Option<GlobalRef>> = Mutex::new(None);
static SINKS: LazyLock<Mutex<HashMap<i64, UnboundedSender<PlatformEvent>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT: AtomicI64 = AtomicI64::new(1);

#[derive(Default)]
pub(crate) struct NativeBackend {
    watch: Mutex<Option<Watch>>,
}

struct Watch {
    token: i64,
    bridge: GlobalRef,
}

impl Drop for Watch {
    fn drop(&mut self) {
        sinks().remove(&self.token);
        let bridge = &self.bridge;
        let _ = with_java(|env, application, _| {
            env.call_method(
                bridge.as_obj(),
                "close",
                "(Landroid/content/Context;)V",
                &[JValue::Object(application)],
            )?;
            Ok(())
        });
    }
}

impl From<jni::errors::Error> for ConnectivityError {
    fn from(_: jni::errors::Error) -> Self {
        ErrorKind::Backend.into()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn sinks() -> MutexGuard<'static, HashMap<i64, UnboundedSender<PlatformEvent>>> {
    lock(&SINKS)
}

extern "system" fn on_change(_env: JNIEnv<'_>, _class: JClass<'_>, token: jlong) {
    if let Some(sink) = sinks().get(&token) {
        let _ = sink.send(PlatformEvent);
    }
}

fn bridge(
    env: &mut JNIEnv<'_>,
    application: &JObject<'_>,
) -> Result<GlobalRef, jni::errors::Error> {
    let mut ready = lock(&CLASS);
    if let Some(class) = ready.as_ref() {
        return Ok(class.clone());
    }
    let loader = env
        .call_method(
            application,
            "getClassLoader",
            "()Ljava/lang/ClassLoader;",
            &[],
        )?
        .l()?;
    let name = env.new_string(BRIDGE)?;
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )?
        .l()?;
    let global = env.new_global_ref(class)?;
    env.register_native_methods(
        <&JClass<'_>>::from(global.as_obj()),
        &[NativeMethod {
            name: "onChange".into(),
            sig: "(J)V".into(),
            fn_ptr: on_change as extern "system" fn(JNIEnv<'_>, JClass<'_>, jlong) as *mut c_void,
        }],
    )?;
    *ready = Some(global.clone());
    Ok(global)
}

fn failure(env: &mut JNIEnv<'_>, error: jni::errors::Error) -> ConnectivityError {
    if !matches!(error, jni::errors::Error::JavaException) {
        return error.into();
    }
    let thrown = env
        .exception_occurred()
        .ok()
        .filter(|throwable| !throwable.is_null());
    let _ = env.exception_clear();
    let is = |env: &mut JNIEnv<'_>, class: &str| {
        thrown.as_ref().is_some_and(|throwable| {
            let found = env.is_instance_of(throwable, class).unwrap_or(false);
            let _ = env.exception_clear();
            found
        })
    };
    if is(env, "java/lang/SecurityException") {
        ErrorKind::PermissionDenied.into()
    } else if is(env, "java/lang/ClassNotFoundException") {
        ErrorKind::NotAvailable.into()
    } else {
        ErrorKind::Backend.into()
    }
}

fn with_java<R>(
    work: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>, &JClass<'_>) -> Result<R, jni::errors::Error>,
) -> Result<R, ConnectivityError> {
    let context = catch_unwind(ndk_context::android_context)
        .map_err(|_| ConnectivityError::new(ErrorKind::NotAvailable))?;
    // SAFETY: the VM is the one ndk-context holds, alive for the process.
    let vm = unsafe { JavaVM::from_raw(context.vm().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    // SAFETY: ndk-context holds a global reference to the application.
    let application = unsafe { JObject::from_raw(context.context().cast()) };
    let outcome = env.with_local_frame(64, |env| {
        let class = bridge(env, &application)?;
        work(env, &application, <&JClass<'_>>::from(class.as_obj()))
    });
    outcome.map_err(|error| failure(&mut env, error))
}

fn query() -> Result<PlatformSnapshot, ConnectivityError> {
    let fields = with_java(|env, application, class| {
        let report = env
            .call_static_method(
                class,
                "snapshot",
                "(Landroid/content/Context;)[Ljava/lang/String;",
                &[JValue::Object(application)],
            )?
            .l()?;
        let report = JObjectArray::from(report);
        let mut fields = Vec::new();
        for index in 0..env.get_array_length(&report)? {
            let field = JString::from(env.get_object_array_element(&report, index)?);
            fields.push(String::from(env.get_string(&field)?));
            env.delete_local_ref(field)?;
        }
        Ok(fields)
    })?;
    android_wire::snapshot(&fields).ok_or_else(|| ErrorKind::Backend.into())
}

pub(crate) fn system_get(url: &str, timeout: Duration) -> Option<u16> {
    let millis = jint::try_from(timeout.as_millis())
        .unwrap_or(jint::MAX)
        .max(1);
    let status = with_java(|env, _, class| {
        let url = env.new_string(url)?;
        env.call_static_method(
            class,
            "status",
            "(Ljava/lang/String;I)I",
            &[JValue::Object(&url), JValue::Int(millis)],
        )?
        .i()
    })
    .ok()?;
    u16::try_from(status).ok()
}

impl Backend for NativeBackend {
    fn snapshot(&self) -> BackendFuture<'_, Result<PlatformSnapshot, ConnectivityError>> {
        Box::pin(async {
            crate::rt::blocking(query)
                .await
                .unwrap_or_else(|| Err(ErrorKind::Backend.into()))
        })
    }

    fn watch(&self, sink: UnboundedSender<PlatformEvent>) -> Result<(), ConnectivityError> {
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        sinks().insert(token, sink);
        let registered = with_java(|env, application, class| {
            let bridge = env
                .call_static_method(
                    class,
                    "watch",
                    WATCH,
                    &[JValue::Object(application), JValue::Long(token)],
                )?
                .l()?;
            env.new_global_ref(bridge)
        });
        match registered {
            Ok(bridge) => {
                let previous = lock(&self.watch).replace(Watch { token, bridge });
                drop(previous);
                Ok(())
            }
            Err(error) => {
                sinks().remove(&token);
                Err(error)
            }
        }
    }

    fn stop_watching(&self) {
        let watch = lock(&self.watch).take();
        drop(watch);
    }
}
