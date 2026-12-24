package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class ServerAddressTest {
    private ServerAddressTest() {}

    static void testTypedAddresses() {
        eq("http://192.168.1.1:7373", ServerAddress.origin(" 192.168.1.1 "));
        eq("http://192.168.1.1:8080", ServerAddress.origin("192.168.1.1:8080"));
        eq("http://openwrt.lan:7373", ServerAddress.origin("http://OpenWrt.lan:7373/ui"));
        eq("https://nas.example.org:443", ServerAddress.origin("https://nas.example.org"));
        eq("http://[fd00::1]:7373", ServerAddress.origin("[fd00::1]"));
        for (String wrong : new String[]{"", "192.168.1.1:0", "192.168.1.1:70000", "ftp://nas", "a b", "user@nas", "nas:port"}) {
            eq(null, ServerAddress.origin(wrong));
        }
    }

    static void testPartsAndTheLikelyRouter() {
        eq("192.168.1.1", ServerAddress.host("http://192.168.1.1:7373"));
        eq("[fd00::1]", ServerAddress.host("http://[fd00::1]:7373"));
        eq("192.168.1.1:7373", ServerAddress.shown("http://192.168.1.1:7373"));
        eq("https://nas:443", ServerAddress.shown("https://nas:443"));
        eq("192.168.0.1:7373", ServerAddress.router("192.168.0.235"));
        eq("", ServerAddress.router(null));
    }
}
