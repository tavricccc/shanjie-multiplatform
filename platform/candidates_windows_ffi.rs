/// Windows extension: 0 preserves upstream's left anchor; 1 selects to the right.
/// Call before composition starts, using the same live-handle contract as core ABI.
#[no_mangle]
pub unsafe extern "C" fn shanjie_windows_set_candidate_anchor(engine: *mut ShanjieEngine, right: u32) -> i32 {
    guard(|| {
        if engine.is_null() { return SHANJIE_ERR_NULL; }
        if right > 1 { return SHANJIE_ERR_INVALID; }
        unsafe { (*engine).0.set_candidate_anchor(right != 0); }
        SHANJIE_OK
    })
}

/// Windows extension: flags bit0 = forward (Page Down), bit1 = wrap at the ends.
#[no_mangle]
pub unsafe extern "C" fn shanjie_windows_page_candidates(engine: *mut ShanjieEngine, flags: u32, out: *mut *mut ShanjieOutput) -> i32 {
    guard(|| {
        if !unsafe { clear_out(out) } || engine.is_null() { return SHANJIE_ERR_NULL; }
        if flags > 3 { return SHANJIE_ERR_INVALID; }
        match unsafe { (*engine).0.page_windows_candidates(flags & 1 != 0, flags & 2 != 0) } {
            Ok(value) => unsafe { emit(value,out) },
            Err(_) => SHANJIE_ERR_INTERNAL,
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn shanjie_windows_cycle_candidate(engine: *mut ShanjieEngine, out: *mut *mut ShanjieOutput) -> i32 {
    guard(|| {
        if !unsafe { clear_out(out) } || engine.is_null() { return SHANJIE_ERR_NULL; }
        match unsafe { (*engine).0.cycle_windows_candidate() } {
            Ok(value) => unsafe { emit(value,out) },
            Err(_) => SHANJIE_ERR_INTERNAL,
        }
    })
}
