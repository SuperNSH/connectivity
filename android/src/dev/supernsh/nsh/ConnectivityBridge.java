package dev.supernsh.nsh;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.telephony.TelephonyManager;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayList;

public final class ConnectivityBridge extends ConnectivityManager.NetworkCallback {
    private static final int[] TRANSPORTS = {0, 1, 2, 3, 4, 5, 6, 8, 9, 10};

    private final long token;
    private String link = "";
    private String capability = "";

    private ConnectivityBridge(long token) {
        this.token = token;
    }

    private static native void onChange(long token);

    public static ConnectivityBridge watch(Context context, long token) {
        ConnectivityBridge bridge = new ConnectivityBridge(token);
        manager(context).registerDefaultNetworkCallback(bridge);
        return bridge;
    }

    public void close(Context context) {
        manager(context).unregisterNetworkCallback(this);
    }

    @Override
    public void onAvailable(Network network) {
        link = "";
        capability = "";
        onChange(token);
    }

    @Override
    public void onLost(Network network) {
        link = "";
        capability = "";
        onChange(token);
    }

    @Override
    public void onLinkPropertiesChanged(Network network, LinkProperties properties) {
        String now = network + " " + properties.getInterfaceName() + " " + addresses(properties);
        if (!now.equals(link)) {
            link = now;
            onChange(token);
        }
    }

    @Override
    public void onCapabilitiesChanged(Network network, NetworkCapabilities capabilities) {
        String now = network + " " + transports(capabilities)
                + capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                + capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                + capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL);
        if (!now.equals(capability)) {
            capability = now;
            onChange(token);
        }
    }

    public static String[] snapshot(Context context) {
        ConnectivityManager manager = manager(context);
        Network active = manager.getActiveNetwork();
        NetworkCapabilities current = active == null ? null : manager.getNetworkCapabilities(active);
        ArrayList<String> out = new ArrayList<>();
        out.add(current == null ? "" : transports(current));
        out.add(flag(current != null
                && !current.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)));
        out.add(flag(current != null
                && current.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL)));
        for (Network network : manager.getAllNetworks()) {
            NetworkCapabilities capabilities = manager.getNetworkCapabilities(network);
            LinkProperties properties = manager.getLinkProperties(network);
            if (capabilities == null || properties == null || properties.getInterfaceName() == null) {
                continue;
            }
            out.add(properties.getInterfaceName());
            out.add(transports(capabilities));
            out.add(flag(network.equals(active)));
            out.add(addresses(properties));
            wifi(context, capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI), out);
            cellular(context, capabilities.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR), out);
        }
        return out.toArray(new String[0]);
    }

    public static int status(String url, int timeoutMs) {
        HttpURLConnection connection = null;
        try {
            connection = (HttpURLConnection) new URL(url).openConnection();
            connection.setInstanceFollowRedirects(false);
            connection.setUseCaches(false);
            connection.setConnectTimeout(timeoutMs);
            connection.setReadTimeout(timeoutMs);
            return connection.getResponseCode();
        } catch (Exception error) {
            return -1;
        } finally {
            if (connection != null) {
                connection.disconnect();
            }
        }
    }

    private static ConnectivityManager manager(Context context) {
        return (ConnectivityManager) context.getSystemService(Context.CONNECTIVITY_SERVICE);
    }

    private static String flag(boolean value) {
        return value ? "1" : "0";
    }

    private static String transports(NetworkCapabilities capabilities) {
        StringBuilder found = new StringBuilder();
        for (int transport : TRANSPORTS) {
            if (capabilities.hasTransport(transport)) {
                found.append(transport).append(',');
            }
        }
        return found.toString();
    }

    private static String addresses(LinkProperties properties) {
        StringBuilder found = new StringBuilder();
        for (LinkAddress address : properties.getLinkAddresses()) {
            found.append(address.getAddress().getHostAddress())
                    .append('/')
                    .append(address.getPrefixLength())
                    .append(',');
        }
        return found.toString();
    }

    private static void wifi(Context context, boolean present, ArrayList<String> out) {
        String ssid = "";
        String bssid = "";
        String rssi = "";
        String frequency = "";
        String speed = "";
        if (present) {
            try {
                WifiManager manager = (WifiManager) context.getSystemService(Context.WIFI_SERVICE);
                WifiInfo info = manager == null ? null : manager.getConnectionInfo();
                if (info != null) {
                    ssid = info.getSSID() == null ? "" : info.getSSID();
                    bssid = info.getBSSID() == null ? "" : info.getBSSID();
                    rssi = String.valueOf(info.getRssi());
                    frequency = String.valueOf(info.getFrequency());
                    speed = String.valueOf(info.getLinkSpeed());
                }
            } catch (SecurityException refused) {
                ssid = "";
            }
        }
        out.add(ssid);
        out.add(bssid);
        out.add(rssi);
        out.add(frequency);
        out.add(speed);
    }

    private static void cellular(Context context, boolean present, ArrayList<String> out) {
        String technology = "";
        String carrier = "";
        TelephonyManager manager = present
                ? (TelephonyManager) context.getSystemService(Context.TELEPHONY_SERVICE)
                : null;
        if (manager != null) {
            carrier = manager.getNetworkOperatorName() == null ? "" : manager.getNetworkOperatorName();
            try {
                technology = String.valueOf(manager.getDataNetworkType());
            } catch (SecurityException | UnsupportedOperationException refused) {
                technology = "";
            }
        }
        out.add(technology);
        out.add(carrier);
    }
}
