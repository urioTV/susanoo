use super::*;
fn request(op: i32) -> Request {
    Request {
        op,
        source: 0,
        rect: [0; 4],
        other: [0; 4],
        values: [0.0; 8],
        now: 0.0,
        data: std::ptr::null(),
        length: 0,
        text: std::ptr::null(),
        result: std::ptr::null_mut(),
    }
}
#[test]
fn null_packets_and_disposed_objects_fail_without_unwinding() {
    let mut out = Reply::default();
    unsafe {
        assert_eq!(entry(1, std::ptr::null(), &mut out), 0);
    }
    let r = request(op::INFO);
    unsafe {
        assert_eq!(entry(123456, &r, &mut out), 0);
        assert!(
            CStr::from_ptr(last_error())
                .to_str()
                .unwrap()
                .contains("Disposed")
        );
    }
}
/// The C ABI's opcode list, in its order, kept here after the old host ABI was
/// deleted: the numbers are the crate's (`susanoo_ruby::bitmap::op`) and the
/// store names them by the same numbers. Moving or renaming one is a change a
/// stored script never sees but the packet does, so this list pins it.
const OPCODE_NAMES: &[&str] = &[
    "CREATE",
    "LOAD",
    "CLONE",
    "FREE",
    "INFO",
    "TEXTURE",
    "PIXELS",
    "BLIT",
    "FILL",
    "GRADIENT",
    "CLEAR",
    "BLUR",
    "RADIAL",
    "HUE",
    "GET_PIXEL",
    "SET_PIXEL",
    "RAW",
    "REPLACE",
    "SAVE",
    "TEXT",
    "TEXT_SIZE",
    "PLAY",
    "STOP",
    "SEEK",
    "NEXT",
    "PREVIOUS",
    "FPS",
    "LOOP",
    "ADD_FRAME",
    "REMOVE_FRAME",
    "HIRES",
    "CHILD_CREATE",
    "CHILD_UPDATE",
    "TAINT",
    "GUARD",
    "HIRES_PATH",
    "UPDATE",
    "KEEP",
    "UPDATE_ALL",
    "ALIVE",
    "DISPOSE_ALL",
    "FONT",
    "SET_FONT",
    "LOAD_NAME",
];

#[test]
fn opcode_names_and_order_match_the_frozen_abi() {
    // The op numbers are shared with the methods of a Ruby Bitmap
    // (susanoo_ruby::bitmap::op); the store names them by the same numbers.
    let rust = include_str!("../../susanoo-ruby/src/bitmap.rs")
        .split_once("pub mod op {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let fields: Vec<_> = rust
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pub const "))
        .collect();
    assert_eq!(OPCODE_NAMES.len(), fields.len());
    for (i, (expected, r)) in OPCODE_NAMES.iter().zip(fields).enumerate() {
        let (name, value) = r.split_once(": i32 = ").unwrap();
        assert_eq!(*expected, name);
        assert_eq!(value.trim_end_matches(';').parse::<usize>().unwrap(), i);
    }
}

/// `Bitmap::changeCount`: every change to the pixels bumps the counter the
/// tilemaps compare once a frame, and reading never does.
#[test]
fn every_pixel_change_bumps_the_change_counter() {
    let mut store = Store::default();
    store.objects.insert(7, Bitmap::new([4, 4]));
    let before = store.objects[&7].changes;
    store.clear(7).unwrap();
    assert_eq!(store.objects[&7].changes, before + 1);
    let mut out = Reply::default();
    store.execute(7, &request(op::INFO), &mut out).unwrap();
    assert_eq!(out.values[11], f64::from(before + 1));
    store.execute(7, &request(op::ALIVE), &mut out).unwrap();
    assert_eq!(store.objects[&7].changes, before + 1);
}

/// The C++ `releaseResources` + `afterDispose` pair: disposing a lores bitmap
/// disposes its hires twin, and it detaches itself from the twin's `lores`.
#[test]
fn releasing_a_lores_bitmap_disposes_its_twin() {
    let mut store = Store::default();
    store.objects.insert(3, Bitmap::new([2, 2]));
    store.objects.insert(4, Bitmap::new([2, 2]));
    store.link(3, 4).unwrap();
    store.release(3);
    assert!(!store.objects.contains_key(&3), "the lores is gone");
    assert!(
        !store.objects.contains_key(&4),
        "the hires twin is disposed with it"
    );
}

/// A disposed bitmap is not alive, and a second release is harmless (the GC
/// releases what `dispose` released).
#[test]
fn a_released_bitmap_is_not_alive_and_releases_twice_harmlessly() {
    let mut store = Store::default();
    store.objects.insert(5, Bitmap::new([1, 1]));
    let mut out = Reply::default();
    store.execute(5, &request(op::ALIVE), &mut out).unwrap();
    assert_eq!(out.values[0], 1.0);
    store.release(5);
    store.release(5);
    store.execute(5, &request(op::ALIVE), &mut out).unwrap();
    assert_eq!(out.values[0], 0.0);
    assert!(store.execute(5, &request(op::INFO), &mut out).is_err());
}

/// What `op::CREATE` does, with the host's create stubbed out: there is no
/// device here, so `made` and an `objects.insert` stand in for `create` (which
/// records through `made`). The rollback is what these tests are about.
fn make_with_twin(request: &mut Transaction<'_>, lores: i32, hires: i32) {
    request.objects.insert(lores, Bitmap::new([2, 2]));
    request.made(lores);
    request.objects.insert(hires, Bitmap::new([4, 4]));
    request.made(hires);
    request.link(lores, hires).unwrap();
}

/// One request is one transaction: what it creates belongs to it until it
/// commits, and a request that fails frees it. Its caller only learns an id from
/// the reply it never gets, so nothing else could ever release it.
#[test]
fn a_failed_request_frees_what_it_made_and_nothing_else() {
    let mut store = Store::default();
    // An earlier request's bitmap: handed over, and not this request's to free.
    store.objects.insert(1, Bitmap::new([2, 2]));
    {
        let mut request = Transaction::begin(&mut store);
        make_with_twin(&mut request, 2, 3);
        // No commit: the request failed after its creates.
    }
    assert!(store.objects.contains_key(&1), "the caller's bitmap stays");
    assert!(
        !store.objects.contains_key(&2),
        "the bitmap the request made is gone"
    );
    assert!(
        !store.objects.contains_key(&3),
        "and its hires twin with it"
    );
    assert!(store.created.is_empty(), "the ledger is empty again");
    assert_eq!(store.depth, 0, "no request is left running");
}

/// A request that reaches its reply hands its bitmaps over: the transaction
/// frees nothing, and the ledger is what the next request starts from.
#[test]
fn a_committed_request_hands_its_bitmaps_to_the_caller() {
    let mut store = Store::default();
    {
        let mut request = Transaction::begin(&mut store);
        make_with_twin(&mut request, 2, 3);
        request.commit();
    }
    assert!(store.objects.contains_key(&2));
    assert!(store.objects.contains_key(&3));
    assert!(store.created.is_empty());
    assert_eq!(store.depth, 0);
}

/// The store's calls nest (a hires twin's op, a clone of a twin). A nested
/// request rolls back only what it made, and what it committed stays recorded
/// for the request that called it.
#[test]
fn a_nested_request_rolls_back_only_what_it_made() {
    let mut store = Store::default();
    {
        let mut outer = Transaction::begin(&mut store);
        make_with_twin(&mut outer, 2, 3);
        {
            let mut inner = Transaction::begin(&mut outer);
            inner.objects.insert(4, Bitmap::new([2, 2]));
            inner.made(4);
            // No commit: the nested call failed.
        }
        assert_eq!(
            outer.created.len(),
            2,
            "the outer request keeps its own ledger"
        );
        outer.commit();
    }
    assert!(store.objects.contains_key(&2));
    assert!(store.objects.contains_key(&3));
    assert!(
        !store.objects.contains_key(&4),
        "the nested call took its own"
    );
}

/// A nested commit is not the caller's: the bitmap it hands over is still the
/// outer request's to free, so an outer failure frees it too.
#[test]
fn an_outer_failure_frees_what_a_nested_request_committed() {
    let mut store = Store::default();
    {
        let mut outer = Transaction::begin(&mut store);
        make_with_twin(&mut outer, 5, 6);
        {
            let mut inner = Transaction::begin(&mut outer);
            inner.objects.insert(7, Bitmap::new([2, 2]));
            inner.made(7);
            inner.commit();
        }
        // No commit for the outer request: it failed after the nested call.
    }
    assert!(!store.objects.contains_key(&5));
    assert!(!store.objects.contains_key(&6));
    assert!(
        !store.objects.contains_key(&7),
        "a nested commit hands its bitmap to the outer request, not to the caller"
    );
    assert_eq!(store.depth, 0);
    assert!(store.created.is_empty());
}

/// A panic is a failed request too: the transaction frees what it made while the
/// panic unwinds to the C ABI's own catch.
#[test]
fn a_panicking_request_frees_what_it_made() {
    let mut store = Store::default();
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut request = Transaction::begin(&mut store);
        make_with_twin(&mut request, 2, 3);
        panic!("a host bug in the middle of a request");
    }));
    assert!(panic.is_err());
    assert!(store.objects.is_empty(), "nothing survives the panic");
    assert!(store.created.is_empty());
    assert_eq!(store.depth, 0);
}

/// The wrapper is what makes the rule hold for every op: `execute` closes its
/// transaction on both paths, and a failing op frees only what it made itself.
#[test]
fn execute_closes_its_transaction_on_both_paths() {
    let mut store = Store::default();
    store.objects.insert(7, Bitmap::new([4, 4]));
    let mut out = Reply::default();
    store.execute(7, &request(op::ALIVE), &mut out).unwrap();
    assert_eq!(store.depth, 0);
    assert!(store.created.is_empty());
    // An id that names nothing: the op fails before it reaches its reply.
    assert!(store.execute(99, &request(op::INFO), &mut out).is_err());
    assert_eq!(store.depth, 0);
    assert!(store.created.is_empty());
    assert!(
        store.objects.contains_key(&7),
        "a failing request frees only what it made"
    );
}

#[test]
fn update_all_steps_every_bitmap_and_needs_no_id() {
    let mut store = Store::default();
    store.objects.insert(7, Bitmap::new([4, 4]));
    store.objects.insert(9, Bitmap::new([4, 4]));
    let mut out = Reply::default();
    let mut r = request(op::UPDATE_ALL);
    r.now = 1.5;
    // An id that names no bitmap: the op is about all of them.
    store.execute(0, &r, &mut out).unwrap();
    // Nothing plays, so nothing moves; the call must still succeed.
    assert_eq!(store.objects.len(), 2);
}

/// No window or event loop: this is the same offscreen GPU path used by
/// renderer unit tests. Run explicitly with the GPU loader in the library
/// path (`SUSANOO_GPU_BACKEND` chooses Vulkan or the OpenGL ES fallback).
#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn host_gpu_hires_child_and_object_contract() {
    let mut s = Store::default();
    let base = s.create([4, 4], None, false).unwrap();
    let high = s.create([8, 8], None, false).unwrap();
    s.link(base, high).unwrap();
    assert!(
        s.link(high, base).is_err(),
        "hires cycles must fail atomically"
    );
    assert_eq!(s.get(high).unwrap().hires, 0);
    s.fill(base, [0, 0, 4, 4], [1.0, 0.0, 0.0, 1.0]).unwrap();
    assert_eq!(s.get_pixel(base, 2, 2).unwrap(), [255.0, 0.0, 0.0, 255.0]);
    s.set_pixel(base, 1, 1, [20.0, 40.0, 60.0, 128.0]).unwrap();
    assert_eq!(s.get_pixel(base, 1, 1).unwrap(), [20.0, 40.0, 60.0, 128.0]);
    let copy = s.clone_bitmap(base, -2).unwrap();
    s.clear(base).unwrap();
    assert_eq!(s.get_pixel(copy, 1, 1).unwrap(), [20.0, 40.0, 60.0, 128.0]);
    let mut effect = request(op::TAINT);
    effect.source = 2;
    s.execute(copy, &effect, &mut Reply::default()).unwrap();
    let ch = s.get(copy).unwrap().hires;
    let pixels = gpu::read(ch);
    let offset = (2 * 8 + 2) * 4;
    assert_eq!(
        &pixels[offset..offset + 4],
        &[10, 20, 30, 0],
        "hires alpha compression must not invert RGB"
    );

    let width = gpu::limit() + 32;
    let parent = s.create([width, 4], None, true).unwrap();
    s.fill(parent, [width - 32, 0, 32, 4], [0.0, 1.0, 0.0, 1.0])
        .unwrap();
    let mut frame = child::Frame::default();
    let mut create = request(op::CHILD_CREATE);
    create.rect = [0, 0, 640, 480];
    create.result = (&mut frame as *mut child::Frame).cast();
    let mut out = Reply::default();
    s.execute(parent, &create, &mut out).unwrap();
    let id = out.values[0] as i32;
    frame.real_zoom = child::Vec2::new(1.0, 1.0);
    frame.real_src_rect = child::IntRect::new(width - 32, 0, 32, 4);
    frame.scene_rect = child::IntRect::new(0, 0, 640, 480);
    frame.has_scene_rect = 1;
    frame.has_scene_orig = 1;
    frame.screen_width = 640;
    frame.screen_height = 480;
    let mut result = child::Output {
        offset: child::Vec2::default(),
        zoom: child::Vec2::default(),
        src_rect: child::IntRect::default(),
        is_visible: 0,
    };
    let mut update = request(op::CHILD_UPDATE);
    update.data = (&frame as *const child::Frame).cast();
    update.length = std::mem::size_of_val(&frame);
    update.result = (&mut result as *mut child::Output).cast();
    s.execute(id, &update, &mut Reply::default()).unwrap();
    assert_ne!(result.is_visible, 0);
    assert_eq!(
        s.get_pixel(id, result.src_rect.x, result.src_rect.y)
            .unwrap(),
        [0.0, 255.0, 0.0, 255.0]
    );
    s.fill(parent, [width - 32, 0, 32, 4], [0.0, 0.0, 1.0, 1.0])
        .unwrap();
    s.execute(id, &update, &mut Reply::default()).unwrap();
    assert_eq!(
        s.get_pixel(id, result.src_rect.x, result.src_rect.y)
            .unwrap(),
        [0.0, 0.0, 255.0, 255.0],
        "parent edits invalidate child plans"
    );
    for id in s.objects.keys().copied().collect::<Vec<_>>() {
        gpu::free(id);
    }
}

/// The sizes a create asks for, so a zero can be seen without a device.
fn hires_plan(scale: f64) -> [f64; 8] {
    let mut values = [0.0; 8];
    values[1] = 1.0; // the host wants a hires companion
    values[2] = scale;
    values
}

/// A 1x1 bitmap with the host's hires scaling on and a factor under 1 made the
/// companion 0x0 ("failed to create bitmap"), and a 1x1 bitmap is exactly what
/// every RGSS3 `Window` makes for its default `contents`, so no window could be
/// built at all. No plan may ask for a zero-size bitmap.
#[test]
fn no_create_plan_asks_for_a_zero_sized_bitmap() {
    // The case that broke the window: 1 * 0.25 rounds to zero.
    assert_eq!(
        create_plan([1, 1], hires_plan(0.25)).unwrap(),
        ([1, 1], Some([1, 1]))
    );
    // Halving a single pixel is still one pixel.
    assert_eq!(
        create_plan([1, 1], hires_plan(0.5)).unwrap(),
        ([1, 1], Some([1, 1]))
    );
    assert_eq!(
        create_plan([2, 2], hires_plan(0.25)).unwrap(),
        ([2, 2], Some([1, 1]))
    );
    // The factors that always worked are unchanged.
    assert_eq!(
        create_plan([4, 4], hires_plan(2.0)).unwrap(),
        ([4, 4], Some([8, 8]))
    );
    assert_eq!(
        create_plan([3, 3], hires_plan(0.5)).unwrap(),
        ([3, 3], Some([2, 2]))
    );
    // No companion unless the host asks for one.
    assert_eq!(create_plan([1, 1], [0.0; 8]).unwrap(), ([1, 1], None));
    // A script asking for nothing is still refused: that guard is not clamped.
    assert!(create_plan([0, 4], hires_plan(1.0)).is_err());
    assert!(create_plan([4, -1], [0.0; 8]).is_err());

    // Every plan there is carries a size the host can make.
    for width in 0..5 {
        for height in 0..5 {
            for scale in [0.1, 0.25, 0.5, 1.0, 1.5, 4.0] {
                if let Ok((main, companion)) = create_plan([width, height], hires_plan(scale)) {
                    assert!(main[0] >= 1 && main[1] >= 1, "{main:?} at {scale}");
                    if let Some(companion) = companion {
                        assert!(
                            companion[0] >= 1 && companion[1] >= 1,
                            "{companion:?} at {scale}"
                        );
                    }
                }
            }
        }
    }
}
