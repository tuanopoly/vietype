// Builds a Windows COFF object (.o) containing a .rsrc section with:
//   - RT_ICON (3) and RT_GROUP_ICON (14) from ../assets/vietype.ico
//   - RT_VERSION (16) from Cargo.toml package version
//   - RT_MANIFEST (24, ID 1) from app.manifest
// Zero external crates or windres required; links cleanly with GNU ld / lld.

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const RT_MANIFEST: u32 = 24;
const LANG_EN_US: u32 = 0x0409;

struct ResItem {
    res_type: u32,
    id: u32,
    lang: u32,
    data: Vec<u8>,
}

fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_utf16_nul(out: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() {
        push_u16(out, u);
    }
    push_u16(out, 0);
}

fn align4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn build_string_entry(key: &str, val: &str) -> Vec<u8> {
    let mut b = Vec::new();
    let val_utf16_len = val.encode_utf16().count() + 1;
    push_u16(&mut b, 0); // wLength placeholder
    push_u16(&mut b, val_utf16_len as u16); // wValueLength in UTF-16 words
    push_u16(&mut b, 1); // wType = text
    push_utf16_nul(&mut b, key);
    align4(&mut b);
    push_utf16_nul(&mut b, val);
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn build_version_info() -> Vec<u8> {
    let maj: u32 = env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap_or(0);
    let min: u32 = env!("CARGO_PKG_VERSION_MINOR").parse().unwrap_or(0);
    let pat: u32 = env!("CARGO_PKG_VERSION_PATCH").parse().unwrap_or(0);
    let ver_str = format!("{}.{}.{}.0", maj, min, pat);

    // StringTable ("040904b0" = US English, Unicode)
    let mut st = Vec::new();
    push_u16(&mut st, 0);
    push_u16(&mut st, 0);
    push_u16(&mut st, 1);
    push_utf16_nul(&mut st, "040904b0");
    align4(&mut st);
    let pairs = [
        ("FileDescription", "Gõ tiếng Việt Telex và VNI"),
        ("FileVersion", ver_str.as_str()),
        ("InternalName", "vietype.exe"),
        ("OriginalFilename", "vietype.exe"),
        ("ProductName", "vietype"),
        ("ProductVersion", ver_str.as_str()),
    ];
    for (k, v) in pairs {
        align4(&mut st);
        st.extend_from_slice(&build_string_entry(k, v));
    }
    let st_len = st.len() as u16;
    st[0..2].copy_from_slice(&st_len.to_le_bytes());

    // StringFileInfo
    let mut sfi = Vec::new();
    push_u16(&mut sfi, 0);
    push_u16(&mut sfi, 0);
    push_u16(&mut sfi, 1);
    push_utf16_nul(&mut sfi, "StringFileInfo");
    align4(&mut sfi);
    sfi.extend_from_slice(&st);
    let sfi_len = sfi.len() as u16;
    sfi[0..2].copy_from_slice(&sfi_len.to_le_bytes());

    // Var ("Translation")
    let mut var = Vec::new();
    push_u16(&mut var, 0);
    push_u16(&mut var, 4);
    push_u16(&mut var, 0);
    push_utf16_nul(&mut var, "Translation");
    align4(&mut var);
    push_u16(&mut var, 0x0409);
    push_u16(&mut var, 0x04B0);
    let var_len = var.len() as u16;
    var[0..2].copy_from_slice(&var_len.to_le_bytes());

    // VarFileInfo
    let mut vfi = Vec::new();
    push_u16(&mut vfi, 0);
    push_u16(&mut vfi, 0);
    push_u16(&mut vfi, 1);
    push_utf16_nul(&mut vfi, "VarFileInfo");
    align4(&mut vfi);
    vfi.extend_from_slice(&var);
    let vfi_len = vfi.len() as u16;
    vfi[0..2].copy_from_slice(&vfi_len.to_le_bytes());

    // VS_VERSIONINFO
    let mut root = Vec::new();
    push_u16(&mut root, 0); // wLength placeholder
    push_u16(&mut root, 52); // wValueLength = sizeof(VS_FIXEDFILEINFO)
    push_u16(&mut root, 0); // wType = binary
    push_utf16_nul(&mut root, "VS_VERSION_INFO");
    align4(&mut root);
    // VS_FIXEDFILEINFO (52 bytes)
    push_u32(&mut root, 0xFEEF04BD); // dwSignature
    push_u32(&mut root, 0x00010000); // dwStrucVersion
    push_u32(&mut root, (maj << 16) | (min & 0xFFFF)); // dwFileVersionMS
    push_u32(&mut root, pat << 16); // dwFileVersionLS
    push_u32(&mut root, (maj << 16) | (min & 0xFFFF)); // dwProductVersionMS
    push_u32(&mut root, pat << 16); // dwProductVersionLS
    push_u32(&mut root, 0x3F); // dwFileFlagsMask
    push_u32(&mut root, 0); // dwFileFlags
    push_u32(&mut root, 0x00040004); // VOS_NT_WINDOWS32
    push_u32(&mut root, 1); // VFT_APP
    push_u32(&mut root, 0); // dwFileSubtype
    push_u32(&mut root, 0); // dwFileDateMS
    push_u32(&mut root, 0); // dwFileDateLS
    align4(&mut root);
    root.extend_from_slice(&sfi);
    align4(&mut root);
    root.extend_from_slice(&vfi);
    let root_len = root.len() as u16;
    root[0..2].copy_from_slice(&root_len.to_le_bytes());
    root
}

fn parse_ico(ico: &[u8]) -> (Vec<ResItem>, ResItem) {
    assert!(ico.len() >= 6, "ico too short");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&ico[0..6]);
    let mut icons = Vec::with_capacity(count);
    for i in 0..count {
        let off = 6 + i * 16;
        let bytes_in_res = u32::from_le_bytes(ico[off + 8..off + 12].try_into().unwrap()) as usize;
        let image_off = u32::from_le_bytes(ico[off + 12..off + 16].try_into().unwrap()) as usize;
        let icon_id = (i + 1) as u16;
        group.extend_from_slice(&ico[off..off + 12]);
        push_u16(&mut group, icon_id);
        icons.push(ResItem {
            res_type: RT_ICON,
            id: icon_id as u32,
            lang: LANG_EN_US,
            data: ico[image_off..image_off + bytes_in_res].to_vec(),
        });
    }
    let grp = ResItem {
        res_type: RT_GROUP_ICON,
        id: 1,
        lang: LANG_EN_US,
        data: group,
    };
    (icons, grp)
}

fn build_rsrc_coff(mut items: Vec<ResItem>) -> Vec<u8> {
    items.sort_by_key(|r| (r.res_type, r.id, r.lang));

    // Group into 3-level tree: type -> id -> lang
    struct LangNode<'a> {
        lang: u32,
        data: &'a [u8],
    }
    struct IdNode<'a> {
        id: u32,
        langs: Vec<LangNode<'a>>,
    }
    struct TypeNode<'a> {
        res_type: u32,
        ids: Vec<IdNode<'a>>,
    }

    let mut tree: Vec<TypeNode> = Vec::new();
    for item in &items {
        if tree.last().map(|t| t.res_type) != Some(item.res_type) {
            tree.push(TypeNode { res_type: item.res_type, ids: Vec::new() });
        }
        let tnode = tree.last_mut().unwrap();
        if tnode.ids.last().map(|n| n.id) != Some(item.id) {
            tnode.ids.push(IdNode { id: item.id, langs: Vec::new() });
        }
        tnode.ids.last_mut().unwrap().langs.push(LangNode { lang: item.lang, data: &item.data });
    }

    // Compute layout offsets inside .rsrc
    let dir_size = |n: usize| -> usize { 16 + n * 8 };
    let mut off = dir_size(tree.len());
    let mut type_dir_offs = Vec::new();
    for t in &tree {
        type_dir_offs.push(off);
        off += dir_size(t.ids.len());
    }
    let mut id_dir_offs = Vec::new();
    for t in &tree {
        for id in &t.ids {
            id_dir_offs.push(off);
            off += dir_size(id.langs.len());
        }
    }
    let data_entries_off = off;
    let total_leaves: usize = items.len();
    off += total_leaves * 16;
    while off % 8 != 0 {
        off += 1;
    }

    let mut leaf_data_offs = Vec::with_capacity(total_leaves);
    for t in &tree {
        for id in &t.ids {
            for l in &id.langs {
                leaf_data_offs.push(off);
                off += l.data.len();
                while off % 8 != 0 {
                    off += 1;
                }
            }
        }
    }
    let rsrc_size = off;
    let mut rsrc = Vec::with_capacity(rsrc_size);

    let write_dir_hdr = |buf: &mut Vec<u8>, count: usize| {
        push_u32(buf, 0); // Characteristics
        push_u32(buf, 0); // TimeDateStamp
        push_u16(buf, 0); // MajorVersion
        push_u16(buf, 0); // MinorVersion
        push_u16(buf, 0); // NumberOfNamedEntries
        push_u16(buf, count as u16); // NumberOfIdEntries
    };

    // Root directory
    write_dir_hdr(&mut rsrc, tree.len());
    for (ti, t) in tree.iter().enumerate() {
        push_u32(&mut rsrc, t.res_type);
        push_u32(&mut rsrc, 0x8000_0000 | (type_dir_offs[ti] as u32));
    }

    // Type directories
    let mut id_idx = 0usize;
    for t in &tree {
        write_dir_hdr(&mut rsrc, t.ids.len());
        for id in &t.ids {
            push_u32(&mut rsrc, id.id);
            push_u32(&mut rsrc, 0x8000_0000 | (id_dir_offs[id_idx] as u32));
            id_idx += 1;
        }
    }

    // ID directories
    let mut leaf_idx = 0usize;
    for t in &tree {
        for id in &t.ids {
            write_dir_hdr(&mut rsrc, id.langs.len());
            for l in &id.langs {
                push_u32(&mut rsrc, l.lang);
                push_u32(&mut rsrc, (data_entries_off + leaf_idx * 16) as u32);
                leaf_idx += 1;
            }
        }
    }

    // Data entries + relocations
    let mut relocs: Vec<u32> = Vec::with_capacity(total_leaves);
    leaf_idx = 0;
    for t in &tree {
        for id in &t.ids {
            for l in &id.langs {
                let entry_off = rsrc.len() as u32;
                relocs.push(entry_off); // OffsetToData field needs IMAGE_REL_AMD64_ADDR32NB
                push_u32(&mut rsrc, leaf_data_offs[leaf_idx] as u32); // offset within .rsrc
                push_u32(&mut rsrc, l.data.len() as u32);
                push_u32(&mut rsrc, 0); // CodePage
                push_u32(&mut rsrc, 0); // Reserved
                leaf_idx += 1;
            }
        }
    }

    while rsrc.len() % 8 != 0 {
        rsrc.push(0);
    }

    // Raw leaf payloads
    for t in &tree {
        for id in &t.ids {
            for l in &id.langs {
                rsrc.extend_from_slice(l.data);
                while rsrc.len() % 8 != 0 {
                    rsrc.push(0);
                }
            }
        }
    }
    assert_eq!(rsrc.len(), rsrc_size);

    // Build x86_64 COFF object with 1 section (.rsrc) and 1 symbol (.rsrc)
    let header_size = 20usize;
    let sect_hdr_size = 40usize;
    let raw_data_ptr = (header_size + sect_hdr_size) as u32;
    let relocs_ptr = raw_data_ptr + rsrc.len() as u32;
    let symtab_ptr = relocs_ptr + (relocs.len() * 10) as u32;

    let mut obj = Vec::with_capacity(symtab_ptr as usize + 18 + 4);
    // COFF File Header (20 bytes)
    push_u16(&mut obj, 0x8664); // IMAGE_FILE_MACHINE_AMD64
    push_u16(&mut obj, 1); // NumberOfSections
    push_u32(&mut obj, 0); // TimeDateStamp
    push_u32(&mut obj, symtab_ptr); // PointerToSymbolTable
    push_u32(&mut obj, 1); // NumberOfSymbols
    push_u16(&mut obj, 0); // SizeOfOptionalHeader
    push_u16(&mut obj, 0); // Characteristics

    // Section Header ".rsrc\0\0\0" (40 bytes)
    obj.extend_from_slice(b".rsrc\0\0\0");
    push_u32(&mut obj, 0); // VirtualSize
    push_u32(&mut obj, 0); // VirtualAddress
    push_u32(&mut obj, rsrc.len() as u32); // SizeOfRawData
    push_u32(&mut obj, raw_data_ptr); // PointerToRawData
    push_u32(&mut obj, relocs_ptr); // PointerToRelocations
    push_u32(&mut obj, 0); // PointerToLinenumbers
    push_u16(&mut obj, relocs.len() as u16); // NumberOfRelocations
    push_u16(&mut obj, 0); // NumberOfLinenumbers
    // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ
    push_u32(&mut obj, 0x4000_0040);

    // Section data
    obj.extend_from_slice(&rsrc);

    // Relocations (10 bytes each): IMAGE_REL_AMD64_ADDR32NB = 0x0003 against symbol 0 (.rsrc)
    for r_off in relocs {
        push_u32(&mut obj, r_off);
        push_u32(&mut obj, 0); // SymbolTableIndex = 0 (.rsrc)
        push_u16(&mut obj, 0x0003); // IMAGE_REL_AMD64_ADDR32NB
    }

    // Symbol table (1 symbol, 18 bytes): ".rsrc" section symbol
    obj.extend_from_slice(b".rsrc\0\0\0");
    push_u32(&mut obj, 0); // Value
    push_u16(&mut obj, 1); // SectionNumber = 1
    push_u16(&mut obj, 0); // Type
    obj.push(3); // IMAGE_SYM_CLASS_STATIC
    obj.push(0); // NumberOfAuxSymbols

    // Empty string table (4 bytes: size = 4)
    push_u32(&mut obj, 4);
    obj
}

fn main() {
    println!("cargo:rerun-if-changed=../assets/vietype.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../assets/lang-data.bin.gz");

    // The .rsrc object is a Windows COFF file; other linkers reject it.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico_path = PathBuf::from("../assets/vietype.ico");
    let manifest_path = PathBuf::from("app.manifest");
    let ico = fs::read(&ico_path).expect("read ../assets/vietype.ico");
    let manifest = fs::read(&manifest_path).expect("read app.manifest");

    let (mut items, grp) = parse_ico(&ico);
    items.push(grp);
    items.push(ResItem {
        res_type: RT_VERSION,
        id: 1,
        lang: LANG_EN_US,
        data: build_version_info(),
    });
    items.push(ResItem {
        res_type: RT_MANIFEST,
        id: 1,
        lang: LANG_EN_US,
        data: manifest,
    });

    let coff = build_rsrc_coff(items);
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let obj_path = out_dir.join("vietype_rsrc.o");
    fs::write(&obj_path, coff).expect("write vietype_rsrc.o");

    // Link resource object only into the main vietype binary.
    println!("cargo:rustc-link-arg-bin=vietype={}", obj_path.display());
}
