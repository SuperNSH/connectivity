use nsh_base::theme;
use nsh_connectivity::{Connectivity, FakeBackend, FakeProbe, ProbeOutcome};
use nsh_core::element::desktop::window;
use nsh_core::prelude::*;

#[native_module("rust-app/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    window().id("main").content(|| screen(Connectivity::new()))
}

pub fn fake() -> Connectivity {
    Connectivity::with_backend(FakeBackend::new())
        .with_probe(FakeProbe::answering(ProbeOutcome::Reachable))
}

pub fn screen(connectivity: Connectivity) -> impl IntoElement {
    let owner = Owner::current();
    let status = signal("idle".to_owned());
    let checking = stored(None::<Spawned<()>>);
    let refreshing = stored(None::<Spawned<()>>);

    let check = {
        let connectivity = connectivity.clone();
        move || {
            let connectivity = connectivity.clone();
            status.set("checking".to_owned());
            let task = owner.run(|| {
                spawn(async move {
                    match connectivity.check_connectivity().await {
                        Ok(types) => {
                            let names: Vec<&str> = types.iter().map(|kind| kind.as_str()).collect();
                            status.set(names.join(","));
                        }
                        Err(error) => status.set(error.code().to_owned()),
                    }
                })
            });
            drop(checking.replace(Some(task)));
        }
    };

    let refresh = {
        let connectivity = connectivity.clone();
        move || {
            let connectivity = connectivity.clone();
            status.set("refreshing".to_owned());
            let task = owner.run(|| {
                spawn(async move {
                    match connectivity.refresh().await {
                        Ok(state) => status.set(format!(
                            "{} {}",
                            state.connection_type.as_str(),
                            state.is_internet_reachable.as_str()
                        )),
                        Err(error) => status.set(error.code().to_owned()),
                    }
                })
            });
            drop(refreshing.replace(Some(task)));
        }
    };

    view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_6()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(text("nsh-connectivity"))
        .child(text(move || status.get()))
        .child(
            view()
                .test_id("check")
                .role(AccessibilityRole::Button)
                .label("Check")
                .on_press(check)
                .child(text("Check")),
        )
        .child(
            view()
                .test_id("refresh")
                .role(AccessibilityRole::Button)
                .label("Refresh")
                .on_press(refresh)
                .child(text("Refresh")),
        )
}
