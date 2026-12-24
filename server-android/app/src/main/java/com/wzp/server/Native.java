package com.wzp.server;

/** JNI bindings, see crates/wzp-lan-server/src/android.rs. All calls block; keep them off the main thread. */
final class Native {
    static {
        System.loadLibrary("wzp_lan_server");
    }

    private Native() {}

    /** Starts the server (no-op if running). Returns status JSON or {"error": …}. */
    static native String start(String dataDir, int port);

    static native String status();

    static native String stop();

    /** Only while stopped: the next start creates a new token. */
    static native String resetToken(String dataDir);

    /** "side:modules", '1' = dark; empty if the text does not fit. */
    static native String qr(String text);
}
