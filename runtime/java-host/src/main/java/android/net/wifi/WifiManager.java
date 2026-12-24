package android.net.wifi;

public class WifiManager {
    private final WifiInfo info = new WifiInfo();

    public WifiInfo getConnectionInfo() { return info; }
    public boolean isWifiEnabled() { return true; }
    public int getWifiState() { return 3; }
}
