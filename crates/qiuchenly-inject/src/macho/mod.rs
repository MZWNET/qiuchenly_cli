//! Thin and universal (fat) Mach-O load-command patching without moving file contents.

mod header;
mod patch;

#[cfg(test)]
mod tests;

use std::fs;
use std::ops::Range;
use std::path::Path;

use goblin::mach::fat::{FAT_CIGAM, FAT_MAGIC, SIZEOF_FAT_ARCH, SIZEOF_FAT_HEADER};
use goblin::mach::{self, MultiArch};

use crate::{InjectError, Result};

const DYLIB_COMMAND_SIZE: usize = 24;

pub(super) fn patch_binary(path: &Path, load_path: &str, replace: Option<&str>) -> Result<()> {
    if load_path.is_empty() || load_path.as_bytes().contains(&0) {
        return Err(InjectError::invalid_macho(
            "注入库引用路径不能为空或包含 NUL",
        ));
    }
    let mut data = fs::read(path)
        .map_err(|error| InjectError::io(format!("读取 Mach-O {}", path.display()), error))?;
    let changed = match mach::peek(&data, 0)? {
        FAT_MAGIC => {
            let fat = MultiArch::new(&data)?;
            if fat.narches == 0 || fat.narches > (data.len() - SIZEOF_FAT_HEADER) / SIZEOF_FAT_ARCH
            {
                return Err(InjectError::invalid_macho("fat 架构表为空或被截断"));
            }
            let table_end = SIZEOF_FAT_HEADER + fat.narches * SIZEOF_FAT_ARCH;
            let mut arches = fat.arches()?;
            arches.sort_unstable_by_key(|arch| arch.offset);
            let mut previous_end = table_end;
            let mut changed = false;
            for arch in &arches {
                let range = file_range(data.len(), u64::from(arch.offset), u64::from(arch.size))?;
                if range.is_empty() || range.start < previous_end {
                    return Err(InjectError::invalid_macho("fat 切片为空、重叠或覆盖架构表"));
                }
                if arch.align >= 32 || !arch.offset.is_multiple_of(1_u32 << arch.align) {
                    return Err(InjectError::invalid_macho("fat 切片对齐无效"));
                }
                previous_end = range.end;
                changed |= patch::patch_slice(&mut data[range], load_path, replace, Some(arch))
                    .map_err(|source| InjectError::FatSlice {
                        offset: arch.offset,
                        source: Box::new(source),
                    })?;
            }

            changed
        }
        FAT_CIGAM | 0xcafe_babf | 0xbfba_feca => {
            return Err(InjectError::invalid_macho(
                "不支持 FAT64 或字节交换的 fat 容器",
            ));
        }
        _ => patch::patch_slice(&mut data, load_path, replace, None)?,
    };
    if changed {
        fs::write(path, &data)
            .map_err(|error| InjectError::io(format!("写入 Mach-O {}", path.display()), error))?;
    }

    Ok(())
}

fn file_range(length: usize, offset: u64, size: u64) -> Result<Range<usize>> {
    let out_of_bounds = || {
        InjectError::invalid_macho(format!(
            "Mach-O 文件内容越界或被截断: offset={offset}, size={size}, length={length}"
        ))
    };
    let start = usize::try_from(offset).map_err(|_| out_of_bounds())?;
    let size = usize::try_from(size).map_err(|_| out_of_bounds())?;
    let end = start.checked_add(size).ok_or_else(out_of_bounds)?;
    if end > length {
        return Err(out_of_bounds());
    }

    Ok(start..end)
}
