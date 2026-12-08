use crate::{
    catalog::{extension, stem},
    store::atomic,
};
use image::{
    DynamicImage, ImageDecoder, ImageReader, Rgba, RgbaImage,
    codecs::jpeg::JpegEncoder,
    imageops::{self, FilterType},
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn decode(path: &Path) -> io::Result<DynamicImage> {
    if path.metadata()?.len() > 64 * 1024 * 1024 {
        return Err(io::Error::other("La imagen supera los 64 MB"));
    }
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()
        .map_err(io::Error::other)?;
    let orientation = decoder.orientation().map_err(io::Error::other)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    image.apply_orientation(orientation);
    Ok(image)
}
fn jpeg(image: &DynamicImage) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 88)
        .encode_image(&image.to_rgb8())
        .map_err(io::Error::other)?;
    Ok(bytes)
}
/// The poster's most characteristic color as `#rrggbb`, used by clients to tint
/// the detail screen. Saturated, mid-bright hues win over large dark or grey
/// areas; a nearly monochrome poster falls back to its average color.
pub fn accent(path: &Path) -> Option<String> {
    let small = decode(path).ok()?.thumbnail(48, 72).to_rgb8();
    // 24 hue buckets of 15°: weight and weighted channel sums.
    let mut bins = [[0f64; 4]; 24];
    let mut mean = [0f64; 4];
    for p in small.pixels() {
        let [r, g, b] = p.0.map(|c| c as f64 / 255.);
        mean = [mean[0] + 1., mean[1] + r, mean[2] + g, mean[3] + b];
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let delta = max - min;
        if max < 0.15 || delta < 0.1 {
            continue;
        }
        let hue = if max == r {
            60. * (((g - b) / delta).rem_euclid(6.))
        } else if max == g {
            60. * ((b - r) / delta + 2.)
        } else {
            60. * ((r - g) / delta + 4.)
        };
        let weight = (delta / max) * (1. - (max - 0.62).abs());
        let bin = &mut bins[(hue / 15.) as usize % 24];
        *bin = [bin[0] + weight, bin[1] + r * weight, bin[2] + g * weight, bin[3] + b * weight];
    }
    // Neighbouring buckets reinforce each other so a hue split across a
    // boundary still wins against a single strong but tiny accent.
    let score = |i: usize| bins[i][0] + 0.5 * (bins[(i + 23) % 24][0] + bins[(i + 1) % 24][0]);
    let best = (0..24).max_by(|&a, &b| score(a).total_cmp(&score(b)))?;
    let [w, r, g, b] = if bins[best][0] > mean[0] * 0.02 {
        bins[best]
    } else {
        mean
    };
    let hex = |c: f64| ((c / w).clamp(0., 1.) * 255.).round() as u8;
    Some(format!("#{:02x}{:02x}{:02x}", hex(r), hex(g), hex(b)))
}
/// Stores a title logo as a transparent PNG no wider than 800 px.
pub fn logo(src: &Path, dst: &Path) -> io::Result<()> {
    let image = decode(src)?;
    let image = if image.width() > 800 {
        image.resize(800, u32::MAX, FilterType::Lanczos3)
    } else {
        image
    };
    let mut bytes = Vec::new();
    image
        .to_rgba8()
        .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .map_err(io::Error::other)?;
    atomic(dst, &bytes)
}
pub fn artwork(src: &Path, dst: &Path, backdrop: bool) -> io::Result<()> {
    let image = decode(src)?;
    let image = if backdrop && image.width() > 1920 {
        image.resize(1920, u32::MAX, FilterType::Lanczos3)
    } else {
        image
    };
    atomic(dst, &jpeg(&image)?)
}
struct Crop {
    contain: bool,
    zoom: f64,
    x: f64,
    y: f64,
    bg: String,
}
impl Default for Crop {
    fn default() -> Self {
        Self {
            contain: false,
            zoom: 1.,
            x: 0.,
            y: 0.,
            bg: "difuminado".into(),
        }
    }
}
impl Crop {
    fn render(&self, src: &DynamicImage) -> io::Result<Vec<u8>> {
        let (w, h) = (src.width(), src.height());
        let zoom = if self.contain {
            1.
        } else {
            self.zoom.clamp(1., 8.)
        };
        let side = ((w.min(h) as f64 / zoom).round() as u32).clamp(1, w.min(h));
        let offset = |extra: u32, delta: f64| {
            (extra as f64 * (delta.clamp(-1., 1.) + 1.) / 2.).round() as u32
        };
        let square = src
            .crop_imm(
                offset(w - side, if self.contain { 0. } else { self.x }),
                offset(h - side, if self.contain { 0. } else { self.y }),
                side,
                side,
            )
            .resize_exact(512, 512, FilterType::Lanczos3);
        let color = match self.bg.as_str() {
            "negro" => [0, 0, 0, 255],
            "blanco" => [255, 255, 255, 255],
            _ => [32, 32, 36, 255],
        };
        let mut canvas = RgbaImage::from_pixel(512, 512, Rgba(color));
        let fg = if self.contain {
            if self.bg == "difuminado" {
                imageops::overlay(&mut canvas, &square.blur(24.).to_rgba8(), 0, 0);
            }
            src.resize(512, 512, FilterType::Lanczos3)
        } else {
            square
        };
        imageops::overlay(
            &mut canvas,
            &fg.to_rgba8(),
            ((512 - fg.width()) / 2).into(),
            ((512 - fg.height()) / 2).into(),
        );
        jpeg(&DynamicImage::ImageRgba8(canvas))
    }
}
fn valid(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn suggest(path: &Path) -> String {
    let mut id = String::new();
    for raw in stem(path).chars() {
        let c = match raw.to_ascii_lowercase() {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            _ => raw,
        };
        if c.is_ascii_alphanumeric() || c == '-' {
            id.push(c);
        } else if !id.ends_with('_') {
            id.push('_');
        }
        if id.len() >= 40 {
            break;
        }
    }
    let s = id.trim_matches('_');
    if s.is_empty() {
        "avatar".into()
    } else {
        s.into()
    }
}
fn matching(dir: &Path, id: &str, except: Option<&Path>) -> Option<PathBuf> {
    dir.read_dir().ok()?.flatten().map(|e| e.path()).find(|p| {
        Some(p.as_path()) != except
            && matches!(extension(p).as_str(), "jpg" | "jpeg")
            && stem(p).eq_ignore_ascii_case(id)
    })
}
fn unique(dir: &Path, id: &str, except: Option<&Path>) -> String {
    let mut n = 1;
    let mut candidate = id.to_owned();
    while matching(dir, &candidate, except).is_some() {
        n += 1;
        candidate = format!("{}_{}", &id[..id.len().min(36)], n);
    }
    candidate
}
fn import(src: &Path, dir: &Path, id: Option<&str>, replace: bool, crop: &Crop) -> io::Result<()> {
    let id = match id {
        Some(id) if valid(id) => id.to_owned(),
        Some(_) => return Err(io::Error::other("Nombre de avatar inválido")),
        None => unique(dir, &suggest(src), None),
    };
    let previous = matching(dir, &id, None);
    if previous.is_some() && !replace {
        return Err(io::Error::other("El avatar ya existe. Usa --reemplazar."));
    }
    let bytes = crop.render(&decode(src)?)?;
    let out = dir.join(format!("{id}.jpg"));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(&out)?;
        if let Some(p) = previous
            && extension(&p) == "jpeg"
        {
            fs::remove_file(p)?;
        }
    } else {
        tmp.persist_noclobber(&out)?;
    }
    println!("OK    {}", out.display());
    Ok(())
}
fn fix(path: &Path, dir: &Path) -> io::Result<()> {
    let src = decode(path)?;
    let name = stem(path);
    if matches!(extension(path).as_str(), "jpg" | "jpeg")
        && valid(&name)
        && src.width() == 512
        && src.height() == 512
        && path.metadata()?.len() <= 2 * 1024 * 1024
    {
        return Ok(());
    }
    let id = unique(
        dir,
        &if valid(&name) { name } else { suggest(path) },
        Some(path),
    );
    let dest = dir.join(format!("{id}.jpg"));
    let bytes = Crop::default().render(&src)?;
    let backup = dir.join("originales");
    fs::create_dir_all(&backup)?;
    let mut original = backup.join(path.file_name().unwrap());
    let mut suffix = 1;
    while original.exists() {
        suffix += 1;
        original = backup.join(format!("{}_{suffix}.{}", stem(path), extension(path)));
    }
    fs::rename(path, &original)?;
    if let Err(e) = atomic(&dest, &bytes) {
        fs::rename(&original, path)?;
        return Err(e);
    }
    println!("OK    {}", dest.display());
    Ok(())
}
pub fn avatars(args: &[String], dir: &Path) -> io::Result<()> {
    let mut crop = Crop::default();
    let mut replace = false;
    let mut repair = false;
    let mut id = None;
    let mut files = vec![];
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .ok_or_else(|| io::Error::other(format!("Falta el valor de {flag}")))
        };
        match flag.as_str() {
            "--ayuda" | "-h" | "--help" => {
                println!(
                    "lumen-server avatar <imágenes> [--id nombre] [--ajustar] [--zoom n] [--x n] [--y n] [--fondo difuminado|oscuro|blanco|negro] [--reemplazar]\nlumen-server avatar --arreglar"
                );
                return Ok(());
            }
            "--ajustar" => crop.contain = true,
            "--reemplazar" => replace = true,
            "--arreglar" => repair = true,
            "--id" => id = Some(value()?.as_str()),
            "--zoom" | "--x" | "--y" => {
                let n = value()?
                    .replace(',', ".")
                    .parse::<f64>()
                    .map_err(io::Error::other)?;
                if !n.is_finite() {
                    return Err(io::Error::other("Número no válido"));
                }
                match flag.as_str() {
                    "--zoom" => crop.zoom = n,
                    "--x" => crop.x = n,
                    _ => crop.y = n,
                }
            }
            "--fondo" => {
                crop.bg = value()?.to_lowercase();
                if !matches!(
                    crop.bg.as_str(),
                    "difuminado" | "oscuro" | "blanco" | "negro"
                ) {
                    return Err(io::Error::other("Fondo inválido"));
                }
            }
            _ if flag.starts_with("--") => {
                return Err(io::Error::other(format!("Opción desconocida: {flag}")));
            }
            _ => files.push(PathBuf::from(flag)),
        }
    }
    fs::create_dir_all(dir)?;
    if repair {
        files = dir
            .read_dir()?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .filter(|p| {
                matches!(
                    extension(p).as_str(),
                    "jpg"
                        | "jpeg"
                        | "png"
                        | "gif"
                        | "bmp"
                        | "webp"
                        | "ico"
                        | "tga"
                        | "tif"
                        | "tiff"
                )
            })
            .collect();
    } else if files.is_empty() || (id.is_some() && files.len() != 1) {
        return Err(io::Error::other("Consulta el uso con avatar --ayuda"));
    }
    let mut failed = false;
    for src in files {
        let result = if repair {
            fix(&src, dir)
        } else {
            import(&src, dir, id, replace, &crop)
        };
        if let Err(e) = result {
            eprintln!("{}: {e}", src.display());
            failed = true;
        }
    }
    if failed {
        Err(io::Error::other(
            "Algunas imágenes no se pudieron convertir.",
        ))
    } else {
        Ok(())
    }
}

pub fn preview(args: &serde_json::Value) -> io::Result<Vec<u8>> {
    let value = |k: &str, default: f64| {
        args[k]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    };
    let crop = Crop {
        contain: args["contain"] == true,
        zoom: value("zoom", 1.),
        x: value("x", 0.),
        y: value("y", 0.),
        bg: crate::store::string(&args["background"]).into(),
    };
    crop.render(&decode(Path::new(crate::store::string(&args["path"])))?)
}
