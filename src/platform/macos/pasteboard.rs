//! Native macOS NSPasteboard read/write and full UTI snapshot/restore.

use super::ffi::{
    AutoreleasePool, ObjcId, msg_0_id, msg_0_isize, msg_0_ptr, msg_0_usize, msg_1_id,
    msg_1_id_bool, msg_1_id_void, msg_1_usize_id, msg_2_id_bool, msg_2_ptr_usize_id, ns_string,
    ns_string_to_rust, objc_class, objc_sel,
};
use anyhow::{Result, ensure};

/// Full snapshot of all NSPasteboard items and their UTI representations (text, RTF, PNG, file URLs, etc.).
pub(super) struct PasteboardSnapshot {
    items: Vec<Vec<(String, Vec<u8>)>>,
}

const MAX_PASTEBOARD_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;

pub(super) fn pasteboard_snapshot() -> Option<PasteboardSnapshot> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard").ok()? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard").ok()?) };
    if pb.is_null() {
        return None;
    }
    let items_arr = unsafe { msg_0_id(pb, objc_sel("pasteboardItems").ok()?) };
    if items_arr.is_null() {
        return None;
    }
    let sel_count = objc_sel("count").ok()?;
    let sel_at = objc_sel("objectAtIndex:").ok()?;
    let sel_types = objc_sel("types").ok()?;
    let sel_data = objc_sel("dataForType:").ok()?;
    let sel_bytes = objc_sel("bytes").ok()?;
    let sel_length = objc_sel("length").ok()?;

    let n_items = unsafe { msg_0_usize(items_arr, sel_count) };
    if n_items == 0 {
        return None;
    }
    let mut total_bytes = 0usize;
    let mut items = Vec::with_capacity(n_items);
    for i in 0..n_items {
        let item = unsafe { msg_1_usize_id(items_arr, sel_at, i) };
        if item.is_null() {
            continue;
        }
        let types_arr = unsafe { msg_0_id(item, sel_types) };
        if types_arr.is_null() {
            continue;
        }
        let n_types = unsafe { msg_0_usize(types_arr, sel_count) };
        let mut reps = Vec::new();
        for j in 0..n_types {
            let uti_ns = unsafe { msg_1_usize_id(types_arr, sel_at, j) };
            let Some(uti) = (unsafe { ns_string_to_rust(uti_ns) }) else { continue };
            let data = unsafe { msg_1_id(item, sel_data, uti_ns) };
            if data.is_null() {
                continue;
            }
            let len = unsafe { msg_0_usize(data, sel_length) };
            if total_bytes.saturating_add(len) > MAX_PASTEBOARD_SNAPSHOT_BYTES {
                return None;
            }
            let bytes = if len == 0 {
                Vec::new()
            } else {
                let ptr = unsafe { msg_0_ptr(data, sel_bytes) };
                if ptr.is_null() {
                    continue;
                }
                unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
            };
            total_bytes += len;
            reps.push((uti, bytes));
        }
        if !reps.is_empty() {
            items.push(reps);
        }
    }
    (!items.is_empty()).then_some(PasteboardSnapshot { items })
}

pub(super) fn pasteboard_restore(snap: &PasteboardSnapshot) -> Result<()> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard")? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard")?) };
    ensure!(!pb.is_null(), "NSPasteboard.generalPasteboard returned nil");
    let _ = unsafe { msg_0_isize(pb, objc_sel("clearContents")?) };

    let arr_cls = objc_class("NSMutableArray")? as ObjcId;
    let out_arr = unsafe { msg_0_id(arr_cls, objc_sel("array")?) };
    ensure!(!out_arr.is_null(), "NSMutableArray.array returned nil");

    let item_cls = objc_class("NSPasteboardItem")? as ObjcId;
    let data_cls = objc_class("NSData")? as ObjcId;
    let sel_alloc = objc_sel("alloc")?;
    let sel_init = objc_sel("init")?;
    let sel_autorelease = objc_sel("autorelease")?;
    let sel_data_with = objc_sel("dataWithBytes:length:")?;
    let sel_set_data = objc_sel("setData:forType:")?;
    let sel_add = objc_sel("addObject:")?;

    for reps in &snap.items {
        let item = unsafe {
            let raw = msg_0_id(item_cls, sel_alloc);
            let inited = msg_0_id(raw, sel_init);
            msg_0_id(inited, sel_autorelease)
        };
        if item.is_null() {
            continue;
        }
        for (uti, bytes) in reps {
            let uti_ns = ns_string(uti)?;
            let ns_data = unsafe {
                msg_2_ptr_usize_id(data_cls, sel_data_with, bytes.as_ptr(), bytes.len())
            };
            if !ns_data.is_null() {
                let _ = unsafe { msg_2_id_bool(item, sel_set_data, ns_data, uti_ns) };
            }
        }
        unsafe { msg_1_id_void(out_arr, sel_add, item) };
    }
    let ok = unsafe { msg_1_id_bool(pb, objc_sel("writeObjects:")?, out_arr) };
    ensure!(ok, "NSPasteboard writeObjects: failed");
    Ok(())
}

pub(super) fn pasteboard_get_string() -> Result<String> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard")? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard")?) };
    ensure!(!pb.is_null(), "NSPasteboard.generalPasteboard returned nil");
    let ptype = ns_string("public.utf8-plain-text")?;
    let val = unsafe { msg_1_id(pb, objc_sel("stringForType:")?, ptype) };
    if val.is_null() {
        return Ok(String::new());
    }
    Ok(unsafe { ns_string_to_rust(val) }.unwrap_or_default())
}

pub(super) fn pasteboard_set_string(text: &str) -> Result<()> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard")? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard")?) };
    ensure!(!pb.is_null(), "NSPasteboard.generalPasteboard returned nil");
    let _ = unsafe { msg_0_isize(pb, objc_sel("clearContents")?) };
    let ptype = ns_string("public.utf8-plain-text")?;
    let val = ns_string(text)?;
    let ok = unsafe { msg_2_id_bool(pb, objc_sel("setString:forType:")?, val, ptype) };
    ensure!(ok, "NSPasteboard setString:forType: failed");
    Ok(())
}
