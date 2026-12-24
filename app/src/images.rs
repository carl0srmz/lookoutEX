use std::sync::Arc;

use gpui_kit::gpui::RenderImage;
use smallvec::smallvec;

pub fn rgba_to_render_image(mut img: image::RgbaImage) -> Arc<RenderImage> {
    for px in img.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec![image::Frame::new(img)]))
}
