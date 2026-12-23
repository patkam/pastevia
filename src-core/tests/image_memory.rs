use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use pastevia_lib::picture::Picture;

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        PEAK.fetch_max(NOW.fetch_add(layout.size(), SeqCst) + layout.size(), SeqCst);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), SeqCst);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn peak_of(f: impl FnOnce()) -> usize {
    let before = NOW.load(SeqCst);
    PEAK.store(before, SeqCst);
    f();
    PEAK.load(SeqCst) - before
}

fn with_profile(profile: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = PngEncoder::new(&mut out);
    encoder.set_icc_profile(profile).unwrap();
    encoder
        .write_image(&[1, 2, 3, 255], 1, 1, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

#[test]
fn compressed_profile_cannot_inflate_in_memory() {
    let bomb = with_profile(vec![0; 64 << 20]);
    assert!(bomb.len() < 1 << 20, "bomb is {} bytes", bomb.len());
    let sent = bomb.clone();
    let mut picture = None;
    let check = peak_of(|| picture = Picture::check("image/png", sent).ok());
    assert!(check < 8 << 20, "check used {check} bytes");
    let picture = picture.unwrap();
    let decode = peak_of(|| {
        assert_eq!(picture.rgba().unwrap(), (1, 1, vec![1, 2, 3, 255]));
    });
    assert!(decode < 8 << 20, "decode used {decode} bytes");

    let photo = Picture::check("image/png", with_profile(vec![7; 3000])).unwrap();
    assert_eq!(photo.rgba().unwrap().2, [1, 2, 3, 255]);
}
