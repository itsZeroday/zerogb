use super::{
    FRAMEBUFFER_SIZE,
    SCREEN_WIDTH,
    SCREEN_HEIGHT,
};

const WHITE: u32 = 0xFFFFFF;

/// Double-buffered LCD framebuffer.
#[derive(Debug)]
pub(super) struct Framebuffer {
    front: Box<[u32]>,
    back: Box<[u32]>,
    published_frames: u64,
}

impl Framebuffer {
    /// Creates two blank framebuffers.
    pub(super) fn new() -> Self {
        Self {
            front: vec![WHITE; FRAMEBUFFER_SIZE]
                .into_boxed_slice(),

            back: vec![WHITE; FRAMEBUFFER_SIZE]
                .into_boxed_slice(),

            published_frames: 0,
        }
    }

    /// Returns the latest published display buffer.
    pub(super) fn pixels(&self) -> &[u32] {
        &self.front
    }

    /// Returns the number of published frames.
    pub(super) fn published_frames(&self) -> u64 {
        self.published_frames
    }

    /// Writes a rendered scanline into the drawing buffer.
    pub(super) fn write_scanline(
        &mut self,
        scanline: u8,
        pixels: &[u32; SCREEN_WIDTH],
    ) {
        let line = usize::from(scanline);

        if line >= SCREEN_HEIGHT {
            return;
        }

        let start = line * SCREEN_WIDTH;
        let end = start + SCREEN_WIDTH;

        self.back[start..end].copy_from_slice(pixels);
    }

    /// Publishes the completed drawing buffer.
    pub(super) fn publish(&mut self) {
        std::mem::swap(&mut self.front, &mut self.back);

        self.published_frames += 1;
    }

    /// Blanks the LCD output and discards partial rendering.
    ///
    /// The published frame counter is preserved.
    pub(super) fn clear(&mut self) {
        self.front.fill(WHITE);
        self.back.fill(WHITE);
    }
}