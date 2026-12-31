//! What the models consist of, where they come from and where they are on disk.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub struct File {
    pub name: &'static str,
    /// Address in a fixed version, below [`HOST`]. Empty for files from an archive.
    pub source: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub const HOST: &str = "https://huggingface.co";

/// Models that belong together and are downloaded together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Package {
    /// Keywords and search by content: SigLIP 2, Apache-2.0.
    Search,
    /// Finding and recognizing faces: YuNet, MIT, and SFace, Apache-2.0.
    Faces,
    /// Masks: BiRefNet, MIT, sky segmentation, MIT, and SAM 2.1, Apache-2.0.
    Masks,
    /// Removing things: LaMa, Apache-2.0. The small version only runs on the processor.
    Fill,
    FillFast,
    /// Noise reduction: RawNIND by Benoit Brummer, GPL-3.0.
    Rawnind,
    /// Noise reduction: Okeinla by Ayeda Okambawa, GPL-3.0.
    Okeinla,
}

pub const TOKENS: &str = "tokenizer.json";
/// In full precision: with half of it graphics cards compute something else.
pub const PHOTOS: &str = "vision_model.onnx";
pub const TEXTS: &str = "text_model_fp16.onnx";
pub const FACE_FINDER: &str = "yunet.onnx";
pub const FACE_READER: &str = "sface.onnx";
pub const SUBJECT: &str = "birefnet_lite.onnx";
pub const SKY: &str = "skyseg.onnx";
pub const OBJECT_READER: &str = "vision_encoder.onnx";
pub const OBJECT_MASK: &str = "prompt_encoder_mask_decoder.onnx";

const SEARCH_FILES: &[File] = &[
    File {
        name: TOKENS,
        source: "onnx-community/siglip2-base-patch16-384-ONNX/resolve/99f5d40afb5331b81eecee4bb02c360fbb9cdf8a/tokenizer.json",
        size: 34_363_039,
        sha256: "cb9140fae3ac5122c972d37adf83e1248471a38147ad76f8215c8872c6fd8322",
    },
    File {
        name: PHOTOS,
        source: "onnx-community/siglip2-base-patch16-384-ONNX/resolve/99f5d40afb5331b81eecee4bb02c360fbb9cdf8a/onnx/vision_model.onnx",
        size: 372_975_112,
        sha256: "49ae4958b1098ca995e929d646f7be05a69c65e6344beae07d58c6598ffc5210",
    },
    File {
        name: TEXTS,
        source: "onnx-community/siglip2-base-patch16-384-ONNX/resolve/99f5d40afb5331b81eecee4bb02c360fbb9cdf8a/onnx/text_model_fp16.onnx",
        size: 564_862_230,
        sha256: "70fc4406fb2972672aacfc9e32855ff676fda25c031b9c99429746d53a438cfa",
    },
];

const FACE_FILES: &[File] = &[
    File {
        name: FACE_FINDER,
        source: "opencv/face_detection_yunet/resolve/3cc26e7f1014a5ee5d74a42acee58bafc9d0a310/face_detection_yunet_2023mar.onnx",
        size: 232_589,
        sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
    },
    File {
        name: FACE_READER,
        source: "opencv/face_recognition_sface/resolve/3d7082438a6e4551e840c9b2bb60b71e8da4b524/face_recognition_sface_2021dec.onnx",
        size: 38_696_353,
        sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
    },
];

const MASK_FILES: &[File] = &[
    File {
        name: SUBJECT,
        source: "onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model.onnx",
        size: 224_005_088,
        sha256: "5600024376f572a557870a5eb0afb1e5961636bef4e1e22132025467d0f03333",
    },
    File {
        name: SKY,
        source: "JianyuanWang/skyseg/resolve/3ba8c6df1d9ba9ff26f637c7ba9568ac11a9aa7f/skyseg.onnx",
        size: 175_997_079,
        sha256: "ab9c34c64c3d821220a2886a4a06da4642ffa14d5b30e8d5339056a089aa1d39",
    },
    File {
        name: OBJECT_READER,
        source: "onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/vision_encoder.onnx",
        size: 467_440,
        sha256: "aacf1f7137bb6fffcf6bf166abcfabe28f57a76059254f3fb611c4a64a208119",
    },
    File {
        name: "vision_encoder.onnx_data",
        source: "onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/vision_encoder.onnx_data",
        size: 162_476_288,
        sha256: "260fd1f0a34e72a3dc79a739e563b4facc0ba75504818b433a1f808e66637456",
    },
    File {
        name: OBJECT_MASK,
        source: "onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/prompt_encoder_mask_decoder.onnx",
        size: 213_114,
        sha256: "079c59b261f723ff5c6a125e69b0170a957b21c58738c28d2b0394ecd0587d7f",
    },
    File {
        name: "prompt_encoder_mask_decoder.onnx_data",
        source: "onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/prompt_encoder_mask_decoder.onnx_data",
        size: 20_958_208,
        sha256: "f9e59a584ab8ced21fa812c211bc01084204db1c9e92a5ef4fb3a49972b4e864",
    },
];

/// From the collection of darktable, which has converted both models.
const RAWNIND: File = File {
    name: "rawdenoise-nind.zip",
    source: "https://github.com/darktable-org/darktable-ai/releases/download/release-5.8.0/rawdenoise-nind.dtmodel",
    size: 57_700_134,
    sha256: "53161dc2ecde1e89228b9a3d58b89141862d0654843cadb46690127fadd357e7",
};
const OKEINLA: File = File {
    name: "rawdenoise-okeinla.zip",
    source: "https://github.com/darktable-org/darktable-ai/releases/download/release-5.8.0/rawdenoise-okeinla.dtmodel",
    size: 108_762_386,
    sha256: "57ff0cd566b0e4e9bd820c0772727388a9af85dcb4cc10c7597cf4600d3d23c8",
};

/// For the raw values behind the color pattern.
pub const BAYER: &str = "model_bayer.onnx";
/// For photos that already have all colors in every pixel.
pub const LINEAR: &str = "model_linear.onnx";

pub const FILL: &str = "lama.onnx";

const FILL_FILES: &[File] = &[File {
    name: FILL,
    source: "opencv/inpainting_lama/resolve/aee6d22f0a13e5e35af1c9a1c3afd62841fc6f3f/inpainting_lama_2025jan.onnx",
    size: 92_591_623,
    sha256: "7df918ac3921d3daf0aae1d219776cf0dc4e4935f035af81841b40adcf74fdf2",
}];

const FILL_FAST_FILES: &[File] = &[File {
    name: FILL,
    source: "Carve/LaMa-ONNX/resolve/c3c0c9e468934d62e79c329e35d82dd09ff8c444/lama_fp32.onnx",
    size: 208_044_816,
    sha256: "1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6",
}];

const RAWNIND_FILES: &[File] = &[
    File {
        name: BAYER,
        source: "",
        size: 31_056_425,
        sha256: "da27509dab6a2915da67e988acd86cf71f9d5bbc8d1aa0ed32933578a887b901",
    },
    File {
        name: LINEAR,
        source: "",
        size: 31_053_823,
        sha256: "df957efadcc152c007d5d3b0917bdff9e41c0d4a0efe56584ef30b36393cd181",
    },
];

const OKEINLA_FILES: &[File] = &[File {
    name: BAYER,
    source: "",
    size: 117_179_233,
    sha256: "76077c2312cae19eb87aa7f5c6879d29324f556d4ba06ed36c50c1f021cc9c7c",
}];

impl Package {
    pub const ALL: [Self; 7] =
        [Self::Search, Self::Faces, Self::Masks, Self::Fill, Self::FillFast, Self::Rawnind, Self::Okeinla];

    pub fn files(self) -> &'static [File] {
        match self {
            Self::Search => SEARCH_FILES,
            Self::Faces => FACE_FILES,
            Self::Masks => MASK_FILES,
            Self::Fill => FILL_FILES,
            Self::FillFast => FILL_FAST_FILES,
            Self::Rawnind => RAWNIND_FILES,
            Self::Okeinla => OKEINLA_FILES,
        }
    }

    /// ZIP file that contains all of [`Self::files`].
    pub fn archive(self) -> Option<&'static File> {
        match self {
            Self::Rawnind => Some(&RAWNIND),
            Self::Okeinla => Some(&OKEINLA),
            _ => None,
        }
    }

    /// `models` is the folder all models are in.
    pub fn folder(self, models: &Path) -> PathBuf {
        models.join(match self {
            Self::Search => crate::MODEL,
            Self::Faces => "faces",
            Self::Masks => "masks",
            Self::Fill => "fill",
            Self::FillFast => "fill-fast",
            Self::Rawnind => "denoise-rawnind",
            Self::Okeinla => "denoise-okeinla",
        })
    }

    /// Bytes of the whole download.
    pub fn size(self) -> u64 {
        match self.archive() {
            Some(archive) => archive.size,
            None => self.files().iter().map(|f| f.size).sum(),
        }
    }

    /// Files only get their name once they are complete and checked.
    pub fn is_ready(self, models: &Path) -> bool {
        let folder = self.folder(models);
        self.files().iter().all(|f| std::fs::metadata(folder.join(f.name)).is_ok_and(|m| m.len() == f.size))
    }

    /// Deletes the models and what is left of an unfinished download, nothing else.
    pub fn remove(self, models: &Path) -> io::Result<()> {
        let folder = self.folder(models);
        for file in self.files().iter().chain(self.archive()) {
            for path in [folder.join(file.name), unfinished(&folder.join(file.name))] {
                match std::fs::remove_file(path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
        }
        // Only succeeds if nothing else is in there.
        let _ = std::fs::remove_dir(folder);
        Ok(())
    }
}

/// Name of a file while it is being downloaded.
pub fn unfinished(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_models_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        for package in Package::ALL {
            package.remove(dir.path()).unwrap();
            let folder = package.folder(dir.path());
            std::fs::create_dir(&folder).unwrap();
            let first = folder.join(package.files()[0].name);
            for path in [&first, &unfinished(&first), &folder.join("mine.txt")] {
                std::fs::write(path, "x").unwrap();
            }
            assert!(!package.is_ready(dir.path()));
            package.remove(dir.path()).unwrap();
            let left: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name()).collect();
            assert_eq!(left, ["mine.txt"]);
        }
    }
}
