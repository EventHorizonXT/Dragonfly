package android.net.wifi;

public class WifiInfo {
    public int getIpAddress() {
        // 127.0.0.1 in Android little-endian int format
        return 0x0100007F;
    }
    public String getSSID() { return "\"Dragonfly\""; }
    public String getBSSID() { return "00:00:00:00:00:00"; }
    public String getMacAddress() { return "02:00:00:00:00:00"; }
}
