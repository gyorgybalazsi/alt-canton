package main

import "unsafe"

// The canonical ABI's allocator, which the host calls to pass a string or list in.
// TinyGo's wasm-unknown target does not provide one (its wasip2 target does), and
// wit-bindgen-go's cm package does not either, so it is written here. Under the
// default "leaking" GC nothing is ever freed, so the host-held pointer stays valid.
//
//go:wasmexport cabi_realloc
func cabiRealloc(ptr unsafe.Pointer, oldSize, align, newSize uint32) unsafe.Pointer {
	if newSize == 0 {
		return unsafe.Pointer(uintptr(align))
	}
	buf := make([]uint64, (newSize+7)/8)
	p := unsafe.Pointer(&buf[0])
	if ptr != nil && oldSize > 0 {
		copy(unsafe.Slice((*byte)(p), newSize), unsafe.Slice((*byte)(ptr), oldSize))
	}
	return p
}
