// SPDX-License-Identifier: MIT
//! Copy a marked function and everything it needs out of the running executable.
use object::{Object, ObjectSection, ObjectSymbol, RelocationTarget, SymbolKind};
use std::collections::BTreeMap;

extern "C" {
    static __ehdr_start: u8;
}

pub struct Tasklet {
    /// Position-independent; map it read+execute and call `entry`.
    pub code: Vec<u8>,
    pub entry: usize,
    pub parts: Vec<String>,
}

const R_X86_64_PC32: u32 = 2;
const R_X86_64_PLT32: u32 = 4;
/// References through the global offset table, which the receiver won't have.
/// rustc uses them even for calls inside one crate.
const R_X86_64_GOTPCREL: u32 = 9;
const R_X86_64_GOTPCRELX: u32 = 41;
const R_X86_64_REX_GOTPCRELX: u32 = 42;

pub fn extract(function: *const ()) -> Result<Tasklet, String> {
    let exe = std::fs::read("/proc/self/exe").map_err(|e| e.to_string())?;
    let file = object::File::parse(&*exe).map_err(|e| e.to_string())?;
    let base = std::ptr::addr_of!(__ehdr_start) as u64;

    // Marked symbols by address: end, name.
    let mut marked = BTreeMap::new();
    let mut sections = Vec::new();
    for s in file.sections() {
        if matches!(s.name(), Ok("tasklet_text" | "tasklet_ro")) {
            sections.push(s);
        }
    }
    for s in file.symbols() {
        if s.size() > 0 && sections.iter().any(|x| Some(x.index()) == s.section_index()) {
            marked.insert(s.address(), (s.address() + s.size(), s.name().unwrap_or("?").to_string()));
        }
    }
    let containing = |a: u64| {
        marked.range(..=a).next_back().filter(|(_, (end, _))| a < *end).map(|(start, _)| *start)
    };

    let entry = containing(function as u64 - base).ok_or("function is not marked")?;
    let mut placed: BTreeMap<u64, usize> = BTreeMap::new();
    let mut fixups = Vec::new();
    let mut code = Vec::new();
    let mut parts = Vec::new();
    let mut todo = vec![entry];
    while let Some(start) = todo.pop() {
        if placed.contains_key(&start) {
            continue;
        }
        let (end, name) = &marked[&start];
        let section = sections.iter()
            .find(|s| (s.address()..s.address() + s.size()).contains(&start))
            .ok_or("symbol outside its section")?;
        let bytes = section.data_range(start, end - start).ok().flatten().ok_or("no section data")?;
        code.resize(code.len().next_multiple_of(16), 0xcc);
        let at = code.len();
        placed.insert(start, at);
        code.extend_from_slice(bytes);
        parts.push(name.clone());

        // In a linked file, relocation offsets are addresses.
        for r in relocations(&file, section) {
            let (offset, kind, target, address) = r?;
            if offset < start || offset >= *end {
                continue;
            }
            if ![R_X86_64_PC32, R_X86_64_PLT32, R_X86_64_GOTPCREL, R_X86_64_GOTPCRELX,
                 R_X86_64_REX_GOTPCRELX].contains(&kind) {
                return Err(format!("{name}: unsupported relocation type {kind}"));
            }
            let field = at + (offset - start) as usize;
            let disp = i32::from_le_bytes(code[field..field + 4].try_into().unwrap());
            let mut points_at = (offset + 4).wrapping_add_signed(disp as i64);
            if kind >= R_X86_64_GOTPCREL {
                // Rewrite to a direct reference, as a linker would. Anything
                // else here was already rewritten by the linker.
                let direct = match code[field - 2..field] {
                    [0xff, 0x15] => Some([0x67, 0xe8]), // call *slot -> call target
                    [0xff, 0x25] => Some([0x90, 0xe9]), // jmp *slot -> jmp target
                    [op, modrm] if op == 0x8b && modrm & 0xc7 == 5 => Some([0x8d, modrm]), // mov -> lea
                    _ => None,
                };
                if let Some(bytes) = direct {
                    code[field - 2..field].copy_from_slice(&bytes);
                    points_at = address;
                }
            }
            let dep = containing(points_at)
                .ok_or_else(|| format!("{name}: depends on unmarked {target}"))?;
            fixups.push((field, dep, (points_at - dep) as usize));
            todo.push(dep);
        }
    }
    for (field, dep, inner) in fixups {
        let disp = (placed[&dep] + inner) as i64 - (field + 4) as i64;
        let disp = i32::try_from(disp).map_err(|e| e.to_string())?;
        code[field..field + 4].copy_from_slice(&disp.to_le_bytes());
    }
    Ok(Tasklet { entry: placed[&entry], code, parts })
}

type Reloc = Result<(u64, u32, String, u64), String>;

/// Relocations --emit-relocs left for a section: address, type, target name
/// and target address.
fn relocations(file: &object::File, section: &object::Section) -> Vec<Reloc> {
    section.relocations().map(|(offset, r)| {
        let object::RelocationFlags::Elf { r_type } = r.flags() else {
            return Err("not an ELF relocation".into());
        };
        let RelocationTarget::Symbol(i) = r.target() else {
            return Err("relocation without a symbol".into());
        };
        let s = file.symbol_by_index(i).map_err(|e| e.to_string())?;
        let name = match s.kind() {
            SymbolKind::Section => "section data",
            _ => s.name().unwrap_or("?"),
        };
        Ok((offset, r_type, name.to_string(), s.address()))
    }).collect()
}
