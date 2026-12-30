#![allow(non_snake_case)]
use crate::*;
use jni::{
    objects::{JClass, JString},
    sys::{jboolean, jint, jlong, jstring},
    JNIEnv,
};
use serde_json::json;
fn value(env: &mut JNIEnv<'_>, s: JString<'_>) -> Result<String, E> {
    env.get_string(&s)
        .map(String::from)
        .map_err(|e| err(ErrCode::InvalidArgument, e.to_string()))
}
fn string(env: &JNIEnv<'_>, s: impl AsRef<str>) -> jstring {
    env.new_string(s.as_ref())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
fn optional(env: &JNIEnv<'_>, r: Result<(), E>) -> jstring {
    r.err()
        .map(|e| string(env, e.to_string()))
        .unwrap_or(std::ptr::null_mut())
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nCreate(
    _: JNIEnv,
    _: JClass,
) -> jlong {
    create() as jlong
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nDestroy(
    _: JNIEnv,
    _: JClass,
    h: jlong,
) {
    destroy(h as u64)
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nCommand(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    s: JString,
) -> jstring {
    let r = value(&mut env, s).and_then(|s| command(h as u64, &s));
    optional(&env, r)
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nSnapshot(
    env: JNIEnv,
    _: JClass,
    h: jlong,
) -> jstring {
    string(&env, snapshot(h as u64).unwrap_or_else(error_snapshot))
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nLoadFd(
    env: JNIEnv,
    _: JClass,
    h: jlong,
    fd: jint,
    offset: jlong,
    length: jlong,
    start_ms: jlong,
    autoplay: jboolean,
    next: jboolean,
) -> jstring {
    let r = (|| {
        if offset < 0 || length < -1 || start_ms < 0 {
            return Err(err(
                ErrCode::InvalidArgument,
                "Negative offset/length/position",
            ));
        }
        let src = fdsource(fd, offset as u64, (length >= 0).then_some(length as u64))?;
        submit(
            h as u64,
            if next != 0 {
                Action::Queue(src)
            } else {
                Action::Load(src, start_ms as u64, autoplay != 0)
            },
        )
    })();
    optional(&env, r)
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nAttachUsb(
    env: JNIEnv,
    _: JClass,
    h: jlong,
    fd: jint,
    id: jint,
    _: JString,
) -> jstring {
    let r = owned(fd).and_then(|fd| submit(h as u64, Action::Attach(fd, id)));
    optional(&env, r)
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nImportPreset(
    mut env: JNIEnv,
    _: JClass,
    text: JString,
) -> jstring {
    let r = value(&mut env, text).and_then(|s| dsp::preset::parse(&s));
    string(
        &env,
        match r {
            Ok(cfg) => json!({"config":cfg}),
            Err(e) => json!({"error":e.to_string()}),
        }
        .to_string(),
    )
}
#[no_mangle]
pub extern "system" fn Java_studio_pureblack_engine_NativeBindings_nExportPreset(
    mut env: JNIEnv,
    _: JClass,
    text: JString,
) -> jstring {
    let r = value(&mut env, text)
        .and_then(|s| {
            serde_json::from_str(&s).map_err(|e| err(ErrCode::InvalidArgument, e.to_string()))
        })
        .and_then(|cfg| dsp::preset::export(&cfg));
    string(
        &env,
        match r {
            Ok(t) => json!({"text":t}),
            Err(e) => json!({"error":e.to_string()}),
        }
        .to_string(),
    )
}
