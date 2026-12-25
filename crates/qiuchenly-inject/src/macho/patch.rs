//! In-place replacement and padding-bounded appending of `LC_LOAD_DYLIB` commands.

use std::ops::Range;

use goblin::container::Ctx;
use goblin::mach;
use goblin::mach::fat::FatArch;
use goblin::mach::header::{MH_BUNDLE, MH_DYLIB, MH_EXECUTE, SIZEOF_HEADER_32, SIZEOF_HEADER_64};
use goblin::mach::load_command::{CommandVariant, LC_LOAD_DYLIB, LoadCommand};

use crate::macho::DYLIB_COMMAND_SIZE;
use crate::macho::header::{self, HeaderPadding};
use crate::{InjectError, Result};

struct SliceHeader {
    context: Ctx,
    header_size: usize,
    alignment: usize,
    ncmds: u32,
    sizeofcmds: u32,
    commands_end: usize,
}

impl SliceHeader {
    fn parse(data: &[u8], arch: Option<&FatArch>) -> Result<Self> {
        let (_, context) = mach::parse_magic_and_ctx(data, 0)?;
        let context =
            context.ok_or_else(|| InjectError::invalid_macho("不是受支持的 Mach-O 切片"))?;
        let header_size = if context.is_big() {
            SIZEOF_HEADER_64
        } else {
            SIZEOF_HEADER_32
        };
        if data.len() < header_size {
            return Err(InjectError::invalid_macho("Mach-O header 被截断"));
        }
        let little_endian = context.is_little_endian();
        if let Some(arch) = arch
            && (u32_at(data, 4, little_endian) != arch.cputype
                || u32_at(data, 8, little_endian) != arch.cpusubtype)
        {
            return Err(InjectError::invalid_macho(
                "fat 架构表与 Mach-O 切片 CPU 类型不符",
            ));
        }
        let filetype = u32_at(data, 12, little_endian);
        if !matches!(filetype, MH_EXECUTE | MH_DYLIB | MH_BUNDLE) {
            return Err(InjectError::invalid_macho(format!(
                "不支持 Mach-O 文件类型 0x{filetype:x}"
            )));
        }
        let ncmds = u32_at(data, 16, little_endian);
        let sizeofcmds = u32_at(data, 20, little_endian);
        let sizeofcmds_usize = usize::try_from(sizeofcmds)
            .map_err(|_| InjectError::invalid_macho("Mach-O load commands 越界或被截断"))?;
        if sizeofcmds_usize > data.len() - header_size || ncmds > sizeofcmds / 8 {
            return Err(InjectError::invalid_macho(
                "Mach-O load commands 越界或被截断",
            ));
        }

        Ok(Self {
            context,
            header_size,
            alignment: if context.is_big() { 8 } else { 4 },
            ncmds,
            sizeofcmds,
            commands_end: header_size + sizeofcmds_usize,
        })
    }
}

pub(super) fn patch_slice(
    data: &mut [u8],
    load_path: &str,
    replace: Option<&str>,
    arch: Option<&FatArch>,
) -> Result<bool> {
    let header = SliceHeader::parse(data, arch)?;
    let little_endian = header.context.is_little_endian();
    let mut padding = HeaderPadding {
        slice_len: data.len(),
        commands_end: header.commands_end,
        end: data.len(),
        has_header_section: false,
    };
    let mut position = header.header_size;
    let mut replacement = None;
    let mut already_loaded = false;
    for _ in 0..header.ncmds {
        let remaining = &data[position..header.commands_end];
        if remaining.len() < 8 {
            return Err(InjectError::invalid_macho(
                "Mach-O load command header 被截断",
            ));
        }
        let command_size = usize::try_from(u32_at(remaining, 4, little_endian))
            .map_err(|_| InjectError::invalid_macho("Mach-O load command 长度或对齐无效"))?;
        if command_size < 8
            || !command_size.is_multiple_of(header.alignment)
            || command_size > remaining.len()
        {
            return Err(InjectError::invalid_macho(
                "Mach-O load command 长度或对齐无效",
            ));
        }
        let command_bytes = &remaining[..command_size];
        let mut parsed_size = 0;
        let command = LoadCommand::parse(command_bytes, &mut parsed_size, header.context.le)?;
        if let CommandVariant::LoadDylib(dylib) = &command.command {
            let name = header::command_string(command_bytes, dylib.dylib.name, DYLIB_COMMAND_SIZE)?;
            let name_bytes = &command_bytes[name.clone()];
            already_loaded |= name_bytes == load_path.as_bytes();
            if replacement.is_none() && replace.is_some_and(|old| name_bytes == old.as_bytes()) {
                replacement = Some(position + name.start..position + name.end);
            }
        } else {
            padding.command(
                &command.command,
                command_bytes,
                data,
                position,
                header.context,
            )?;
        }
        position += command_size;
    }
    if position != header.commands_end {
        return Err(InjectError::invalid_macho(
            "Mach-O sizeofcmds 与命令总长度不符",
        ));
    }
    if let Some(old) = replace {
        return replace_load_path(data, load_path, old, replacement, already_loaded);
    }
    if already_loaded {
        return Ok(false);
    }

    append_load_dylib(data, &header, &padding, load_path)
}

fn replace_load_path(
    data: &mut [u8],
    load_path: &str,
    old: &str,
    replacement: Option<Range<usize>>,
    already_loaded: bool,
) -> Result<bool> {
    if let Some(range) = replacement {
        if load_path.len() > range.len() {
            return Err(InjectError::invalid_macho(format!(
                "linkAbility: 新引用路径过长，无法原地替换 {old}"
            )));
        }
        if &data[range.clone()] == load_path.as_bytes() {
            return Ok(false);
        }
        let start = range.start;
        data[range].fill(0);
        data[start..start + load_path.len()].copy_from_slice(load_path.as_bytes());

        return Ok(true);
    }
    if !already_loaded {
        return Err(InjectError::invalid_macho(format!(
            "linkAbility: 找不到引用 {old} 的 LC_LOAD_DYLIB"
        )));
    }

    Ok(false)
}

fn append_load_dylib(
    data: &mut [u8],
    header: &SliceHeader,
    padding: &HeaderPadding,
    load_path: &str,
) -> Result<bool> {
    let command_size = load_path
        .len()
        .checked_add(DYLIB_COMMAND_SIZE + header.alignment)
        .ok_or_else(|| InjectError::invalid_macho("注入库引用路径过长"))?
        & !(header.alignment - 1);
    if !padding.has_header_section || command_size > padding.end - header.commands_end {
        return Err(InjectError::invalid_macho(
            "Mach-O header padding 不足，无法在不移动文件内容的情况下追加 LC_LOAD_DYLIB",
        ));
    }
    let new_end = header.commands_end + command_size;
    if data[header.commands_end..new_end]
        .iter()
        .any(|byte| *byte != 0)
    {
        return Err(InjectError::invalid_macho(
            "Mach-O header padding 含非零内容，拒绝覆盖",
        ));
    }
    let command_size_u32 = u32::try_from(command_size)
        .map_err(|_| InjectError::invalid_macho("LC_LOAD_DYLIB 长度超出 u32"))?;
    let new_ncmds = header
        .ncmds
        .checked_add(1)
        .ok_or_else(|| InjectError::invalid_macho("Mach-O ncmds 溢出"))?;
    let new_sizeofcmds = header
        .sizeofcmds
        .checked_add(command_size_u32)
        .ok_or_else(|| InjectError::invalid_macho("Mach-O sizeofcmds 溢出"))?;
    let dylib_command_size_u32 =
        u32::try_from(DYLIB_COMMAND_SIZE).expect("dylib command size fits in u32");
    let little_endian = header.context.is_little_endian();
    let command = &mut data[header.commands_end..new_end];
    write_u32(command, 0, LC_LOAD_DYLIB, little_endian);
    write_u32(command, 4, command_size_u32, little_endian);
    write_u32(command, 8, dylib_command_size_u32, little_endian);
    write_u32(command, 12, 2, little_endian);
    command[DYLIB_COMMAND_SIZE..DYLIB_COMMAND_SIZE + load_path.len()]
        .copy_from_slice(load_path.as_bytes());
    write_u32(data, 16, new_ncmds, little_endian);
    write_u32(data, 20, new_sizeofcmds, little_endian);

    Ok(true)
}

fn u32_at(data: &[u8], offset: usize, little_endian: bool) -> u32 {
    let bytes = data[offset..offset + 4]
        .try_into()
        .expect("caller validated four-byte field bounds");

    if little_endian {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    }
}

fn write_u32(data: &mut [u8], offset: usize, value: u32, little_endian: bool) {
    let bytes = if little_endian {
        value.to_le_bytes()
    } else {
        value.to_be_bytes()
    };
    data[offset..offset + 4].copy_from_slice(&bytes);
}
