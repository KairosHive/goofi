// The audio SDK's C entries with `process` compiled INTO the node's own crate (r5/W): a bench
// variant of `goofi_sdk::audio::entries!`, included by a wrapper after its `mod node;`. Today's
// DLL links the SDK's own `process` from its static copy of the SDK; the objects call the one in
// goofi_rt. With this wrapper the objects carry their own copy, as the DLL does. The body is
// `goofi_sdk::audio::abi::process` and `with`, word for word; every other entry is the SDK's.
// Only the bench uses it: it tells whether the place of that one function costs the time.

use goofi_sdk::audio::abi as gabi;

static __GOOFI_DESCRIBED: ::std::sync::OnceLock<::std::ffi::CString> = ::std::sync::OnceLock::new();

#[no_mangle]
pub extern "C" fn goofi_describe() -> *const ::std::ffi::c_char {
    gabi::describe_c(&__GOOFI_DESCRIBED, "audio", node::__GOOFI_MANIFEST)
}

unsafe extern "C" fn __goofi_create_raw() -> *mut ::std::ffi::c_void {
    gabi::instance(node::__goofi_create)
}

unsafe fn __goofi_slice<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
    match len {
        0 => &[],
        n => std::slice::from_raw_parts(ptr, n),
    }
}

unsafe fn __goofi_slice_mut<'a, T>(ptr: *mut T, len: usize) -> &'a mut [T] {
    match len {
        0 => &mut [],
        n => std::slice::from_raw_parts_mut(ptr, n),
    }
}

unsafe fn __goofi_with(node: *mut ::std::ffi::c_void, sink: *mut ::std::ffi::c_void, write: gabi::Write, f: impl FnOnce(&mut dyn goofi_sdk::audio::AudioNode)) -> bool {
    let node = &mut **(node as *mut Box<dyn goofi_sdk::audio::AudioNode>);
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(node))) {
        Ok(()) => true,
        Err(p) => {
            let text = goofi_sdk::audio::goofi_core::node::panic_text(p);
            write(sink, gabi::Bytes::of(text.as_bytes()));
            false
        }
    }
}

unsafe extern "C" fn __goofi_process(node: *mut ::std::ffi::c_void, block: *const gabi::BlockDesc, sink: *mut ::std::ffi::c_void, write: gabi::Write) -> bool {
    use goofi_sdk::audio::{Block, Port, PortMut, BLOCK, MAX_PORTS};
    let d = &*block;
    let port = |p: &gabi::PortDesc| Port::new(__goofi_slice(p.data, p.channels as usize * BLOCK), p.channels, p.wired);
    let ins: [Port<'_>; MAX_PORTS] = std::array::from_fn(|i| match i < d.n_ins {
        true => port(&*d.ins.add(i)),
        false => Port::new(&[], 0, false),
    });
    let params: [Port<'_>; MAX_PORTS] = std::array::from_fn(|i| match i < d.n_params {
        true => port(&*d.params.add(i)),
        false => Port::new(&[], 0, false),
    });
    let mut outs: [PortMut<'_>; MAX_PORTS] = std::array::from_fn(|i| match i < d.n_outs {
        true => {
            let o = &*d.outs.add(i);
            PortMut::new(__goofi_slice_mut(o.data, o.channels as usize * BLOCK), o.channels)
        }
        false => PortMut::new(&mut [], 0),
    });
    let mut block = Block {
        ins: &ins[..d.n_ins],
        outs: &mut outs[..d.n_outs],
        params: &params[..d.n_params],
        scalars: __goofi_slice(d.scalars, d.n_scalars),
    };
    __goofi_with(node, sink, write, |n| n.process(&mut block))
}

static __GOOFI_VTABLE: gabi::VTable = gabi::VTable {
    create: __goofi_create_raw,
    destroy: gabi::destroy,
    channels: gabi::channels,
    prepare: gabi::prepare,
    process: __goofi_process,
    feedback: gabi::feedback,
    save: gabi::save,
    load: gabi::load,
};

#[no_mangle]
pub extern "C" fn goofi_audio_node() -> *const gabi::VTable {
    &__GOOFI_VTABLE
}
