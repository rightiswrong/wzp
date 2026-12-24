//! JNI entry points for `com.wzp.server.Native`. One server per process.
//! Every call returns JSON or a plain string; errors come back as
//! `{"error": "…"}` rather than Java exceptions.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jint, jstring};

use crate::LanServer;

static SERVER: Mutex<Option<LanServer>> = Mutex::new(None);

fn server() -> MutexGuard<'static, Option<LanServer>> {
    SERVER.lock().unwrap_or_else(|e| e.into_inner())
}

fn arg(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

/// Run `f` without letting a panic unwind into the JVM.
fn reply(env: JNIEnv, f: impl FnOnce() -> Result<String, String>) -> jstring {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("internal error".into()));
    let text = r.unwrap_or_else(|e| serde_json::json!({ "error": e }).to_string());
    env.new_string(text)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn status_json(s: &Option<LanServer>) -> Result<String, String> {
    match s {
        Some(s) => serde_json::to_string(&s.status()).map_err(|e| e.to_string()),
        None => Ok(r#"{"running":false}"#.into()),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_wzp_server_Native_start(
    mut env: JNIEnv,
    _c: JClass,
    data_dir: JString,
    port: jint,
) -> jstring {
    let dir = PathBuf::from(arg(&mut env, &data_dir));
    reply(env, || {
        let port = u16::try_from(port).map_err(|_| "invalid port".to_string())?;
        let mut s = server();
        if s.is_none() {
            *s = Some(LanServer::start(&dir, port).map_err(|e| format!("{e:#}"))?);
        }
        status_json(&s)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_wzp_server_Native_status(env: JNIEnv, _c: JClass) -> jstring {
    reply(env, || status_json(&server()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_wzp_server_Native_stop(env: JNIEnv, _c: JClass) -> jstring {
    reply(env, || {
        if let Some(s) = server().take() {
            s.stop();
        }
        status_json(&None)
    })
}

/// Only while stopped; the next start creates a new token.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_wzp_server_Native_resetToken(
    mut env: JNIEnv,
    _c: JClass,
    data_dir: JString,
) -> jstring {
    let dir = PathBuf::from(arg(&mut env, &data_dir));
    reply(env, || {
        if server().is_some() {
            return Err("stop the server first".into());
        }
        crate::reset_token(&dir).map_err(|e| e.to_string())?;
        Ok("{}".into())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_wzp_server_Native_qr(
    mut env: JNIEnv,
    _c: JClass,
    text: JString,
) -> jstring {
    let text = arg(&mut env, &text);
    reply(env, || Ok(crate::qr_modules(&text).unwrap_or_default()))
}
