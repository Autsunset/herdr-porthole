use super::remote::{MAX, TEXT_LIMIT};
use crate::Result;
use image::{AnimationDecoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;

pub struct Media {
    pub bytes: Vec<u8>,
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    pub pages: u32,
    pub notice: &'static str,
}

fn dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0
        || height == 0
        || width.max(height) > 16384
        || width as u64 * height as u64 > 25_000_000
    {
        return Err("图片尺寸无效或超过 2500 万像素".into());
    }
    Ok(())
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits
}

fn animation_ok(frames: image::Frames<'_>, pixels: u64) -> Result<bool> {
    for (index, frame) in frames.enumerate() {
        let _ = frame?;
        if index >= 63 || pixels * (index as u64 + 1) > 16_000_000 {
            return Ok(false);
        }
    }
    Ok(true)
}

fn raster(data: Vec<u8>, expected: &str) -> Result<Media> {
    let format = image::guess_format(&data)?;
    let suffix = match (format, expected) {
        (ImageFormat::Jpeg, "jpg" | "jpeg") => "jpg",
        (ImageFormat::Png, "png") => "png",
        (ImageFormat::Gif, "gif") => "gif",
        (ImageFormat::WebP, "webp") => "webp",
        _ => return Err("文件扩展名与图片格式不符".into()),
    };
    let reader = || {
        let mut reader = ImageReader::with_format(Cursor::new(&data), format);
        reader.limits(limits());
        reader
    };
    let (width, height) = reader().into_dimensions()?;
    dimensions(width, height)?;
    let pixels = width as u64 * height as u64;
    let oversized = width.max(height) > 2560;
    let static_only = if oversized {
        true
    } else {
        match format {
            ImageFormat::Gif => {
                let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(&data))?;
                !animation_ok(decoder.into_frames(), pixels)?
            }
            ImageFormat::WebP => {
                let decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(&data))?;
                decoder.has_animation() && !animation_ok(decoder.into_frames(), pixels)?
            }
            ImageFormat::Png => {
                image::codecs::png::PngDecoder::new(Cursor::new(&data))?.is_apng()?
            }
            _ => false,
        }
    };
    let pixels = reader().decode()?;
    if static_only {
        let preview = if oversized {
            pixels.thumbnail(2560, 2560)
        } else {
            pixels
        };
        let mut output = Cursor::new(Vec::new());
        preview.write_to(&mut output, ImageFormat::Png)?;
        return Ok(Media {
            bytes: output.into_inner(),
            format: "png",
            width: preview.width(),
            height: preview.height(),
            pages: 1,
            notice: if oversized {
                "大图已缩小，显示静态预览"
            } else {
                "动画超过预览预算，显示首帧"
            },
        });
    }
    Ok(Media {
        bytes: data,
        format: suffix,
        width,
        height,
        pages: 1,
        notice: "",
    })
}

fn svg(data: Vec<u8>) -> Result<Media> {
    if data.len() > TEXT_LIMIT {
        return Err("SVG 超过 1 MiB".into());
    }
    let text = std::str::from_utf8(&data)?;
    let options = roxmltree::ParsingOptions {
        nodes_limit: 4096,
        allow_dtd: false,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(text, options)?;
    let root = document.root_element();
    if root.tag_name().name() != "svg" {
        return Err("无效的 SVG 根元素".into());
    }
    for node in document.descendants().filter(|node| node.is_element()) {
        if !matches!(
            node.tag_name().name(),
            "svg"
                | "g"
                | "defs"
                | "title"
                | "desc"
                | "path"
                | "rect"
                | "line"
                | "circle"
                | "ellipse"
                | "polygon"
                | "polyline"
                | "text"
                | "tspan"
                | "linearGradient"
                | "radialGradient"
                | "stop"
                | "clipPath"
        ) || node.ancestors().take(34).count() > 32
        {
            return Err("SVG 包含不支持的外部资源、动画或复杂元素".into());
        }
        for attribute in node.attributes() {
            let value = attribute.value().to_ascii_lowercase();
            if attribute.name().starts_with("on")
                || matches!(attribute.name(), "href" | "src" | "style")
                || value.contains("url(") && !value.starts_with("url(#")
            {
                return Err("不加载包含外部资源或脚本的 SVG".into());
            }
        }
    }
    let view = root
        .attribute("viewBox")
        .unwrap_or_default()
        .split([',', ' '])
        .filter(|value| !value.is_empty())
        .take(4)
        .collect::<Vec<_>>();
    let extent = |name: &str, index: usize| -> Result<u32> {
        let length = root
            .attribute(name)
            .or_else(|| view.get(index).copied())
            .ok_or("SVG 无尺寸")?;
        Ok(length.trim_end_matches("px").parse::<f32>()?.ceil() as u32)
    };
    let (width, height) = (extent("width", 2)?, extent("height", 3)?);
    dimensions(width, height)?;
    Ok(Media {
        bytes: data,
        format: "svg",
        width,
        height,
        pages: 1,
        notice: "静态矢量预览",
    })
}

fn pdf(data: &[u8], number: u32) -> Result<Media> {
    use windows::{
        Data::Pdf::{PdfDocument, PdfPageRenderOptions},
        Storage::Streams::*,
        Win32::System::Com::*,
    };
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    if !data.starts_with(b"%PDF-") {
        return Err("无效的 PDF 文件".into());
    }
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let _com = Com;
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::new()?;
    writer.WriteBytes(data)?;
    if stream.WriteAsync(&writer.DetachBuffer()?)?.join()? as usize != data.len() {
        return Err("PDF 数据不完整".into());
    }
    stream.Seek(0)?;
    let doc = PdfDocument::LoadFromStreamAsync(&stream)?.join()?;
    let pages = doc.PageCount()?;
    if number == 0 || number > pages {
        return Err("PDF 页码无效".into());
    }
    let page = doc.GetPage(number - 1)?;
    let size = page.Size()?;
    let factor = (2048. / size.Width.max(size.Height)).min(2.);
    let width = (size.Width * factor).round() as u32;
    let height = (size.Height * factor).round() as u32;
    dimensions(width, height)?;
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(width)?;
    options.SetDestinationHeight(height)?;
    let output = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&output, &options)?
        .join()?;
    page.Close()?;
    let length = output.Size()?;
    if length == 0 || length > MAX as u64 {
        return Err("PDF 页面输出超出预算".into());
    }
    output.Seek(0)?;
    let buffer = output
        .ReadAsync(
            &Buffer::Create(length as u32)?,
            length as u32,
            InputStreamOptions::None,
        )?
        .join()?;
    let mut bytes = vec![0; length as usize];
    DataReader::FromBuffer(&buffer)?.ReadBytes(&mut bytes)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("PDF 页面渲染格式异常".into());
    }
    Ok(Media {
        bytes,
        format: "png",
        width,
        height,
        pages,
        notice: "",
    })
}

pub fn decode(data: Vec<u8>, extension: &str, number: u32, truncated: bool) -> Result<Media> {
    if data.len() > MAX {
        return Err("超过 16 MiB".into());
    }
    match extension {
        "svg" => svg(data),
        "pdf" => pdf(&data, number),
        "jpg" | "jpeg" | "gif" | "png" | "webp" => raster(data, extension),
        _ => {
            if data.contains(&0) {
                return Err("文件包含二进制数据".into());
            }
            let mut bytes = data;
            if let Err(error) = std::str::from_utf8(&bytes) {
                if !truncated || error.error_len().is_some() {
                    return Err("文本不是 UTF-8 编码".into());
                }
                bytes.truncate(error.valid_up_to());
            }
            Ok(Media {
                bytes,
                format: "txt",
                width: 0,
                height: 0,
                pages: 1,
                notice: if truncated { "仅显示前 1 MiB" } else { "" },
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_pdf_page() -> Result<()> {
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for object in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 80] /Resources <<>> >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 80 100] /Resources <<>> >>",
        ] {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", offsets.len()));
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        ));
        let page = decode(pdf.clone().into_bytes(), "pdf", 2, false)?;
        assert_eq!(page.pages, 2);
        assert!(page.height > page.width);
        assert!(decode(pdf.into_bytes(), "pdf", 3, false).is_err());
        Ok(())
    }
    #[test]
    fn bounded_raster_formats() -> Result<()> {
        for (format, name) in [
            (ImageFormat::Png, "png"),
            (ImageFormat::Jpeg, "jpg"),
            (ImageFormat::WebP, "webp"),
            (ImageFormat::Gif, "gif"),
        ] {
            let mut output = Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(4, 3).write_to(&mut output, format)?;
            let preview = decode(output.into_inner(), name, 1, false)?;
            assert_eq!(
                (preview.width, preview.height, preview.format),
                (4, 3, name)
            );
        }
        assert!(dimensions(5001, 5000).is_err());
        assert!(decode(b"not jpeg".to_vec(), "jpg", 1, false).is_err());
        Ok(())
    }
    #[test]
    #[ignore = "Release-only preview measurement"]
    fn stress_hundred_images() -> Result<()> {
        let started = std::time::Instant::now();
        for index in 0..100 {
            let (format, extension) = [
                (ImageFormat::Png, "png"),
                (ImageFormat::Jpeg, "jpg"),
                (ImageFormat::Gif, "gif"),
                (ImageFormat::WebP, "webp"),
            ][index % 4];
            let mut output = Cursor::new(Vec::new());
            let pixels = image::RgbImage::from_pixel(800, 600, image::Rgb([index as u8, 50, 90]));
            pixels.write_to(&mut output, format)?;
            let result = decode(output.into_inner(), extension, 1, false)?;
            assert_eq!((result.width, result.height), (800, 600));
        }
        eprintln!(
            "100 generated 800x600 images: {:?} encoding + preview decoding",
            started.elapsed()
        );
        Ok(())
    }
    #[test]
    fn text_and_vector_boundaries() -> Result<()> {
        let text = decode(vec![b'x', 0xe8, 0x88], "log", 1, true)?;
        assert_eq!(text.bytes, b"x");
        assert!(
            decode(
                b"<svg width='24' height='24'><image href='file:///etc/test'/></svg>".to_vec(),
                "svg",
                1,
                false
            )
            .is_err()
        );
        assert_eq!(
            decode(
                include_bytes!("../../mod/globe.svg").to_vec(),
                "svg",
                1,
                false
            )?
            .width,
            24
        );
        Ok(())
    }
}
