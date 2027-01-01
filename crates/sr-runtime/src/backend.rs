//! What the runtime needs of a renderer: the game's picture from video memory (`vga`), and the Modern Renderer's 3D
//! layer under it (`profile::hioctane_scene`).

use sr_scene::{FrameData, SceneData};

pub trait Backend: Send {
    /// The game's picture has this size from now on.
    fn open(&mut self, width: u32, height: u32) -> Result<(), String>;
    /// The picture, drawn over what the frame has so far: `picture`'s pixels where `mask` is true, as `parts`
    /// (rectangles of it, each anchored to the centre or one side of a widescreen view). `dim`: black over the whole
    /// view first, under the picture, of this strength (0 = none; a fade of the 3D layer).
    fn picture(&mut self, size: (u32, u32), pixels: &[u16], mask: &[bool], parts: &[Part], dim: u8);
    /// Show the frame.
    fn swap(&mut self);
    /// Wait until a frame can be shown without the present blocking (VSync on: the display
    /// has taken the previous one), at most `timeout`. False = not before the timeout.
    fn wait_ready(&mut self, _timeout: std::time::Duration) -> bool {
        true
    }
    /// Upload the scene of a race (once per race; replaces the previous one).
    fn scene(&mut self, scene: &SceneData) -> Result<(), String>;
    /// Draw a frame of the scene, under the picture that follows.
    fn view(&mut self, frame: &FrameData) -> Result<(), String>;
}

/// The rectangle `x0..x1` x `y0..y1` of the picture and where it goes in a widescreen view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub x0: u32,
    pub x1: u32,
    pub y0: u32,
    pub y1: u32,
    /// -1: moved to the left edge, 0: centred, 1: moved to the right edge.
    pub anchor: i32,
}
