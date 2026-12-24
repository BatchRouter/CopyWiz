//! The planner: picks the cheapest way to move each file.
//!
//! The "trick ladder", from cheapest to most expensive:
//! 1. `Clone`: the filesystem shares the blocks (ReFS/Dev Drive, APFS, Btrfs, XFS). Near-instant.
//! 2. `OsCopy`: hand the whole file to the OS copy primitive (Windows CopyFileExW, Linux
//!    copy_file_range, macOS fclonefileat/fcopyfile). Can use server-side copy / offload;
//!    keeps NTFS alternate data streams on Windows.
//! 3. `Buffered`: we read and write ourselves in one thread; lets us hash while copying.
//! 4. `Chunked`: we split a big file into chunks and copy them in parallel with positional I/O;
//!    also hashes while copying.
//!
//! Some tricks conflict: a clone or an OS copy never passes the bytes through us, so verifying it
//! costs an extra read of the source. `Buffered`/`Chunked` hash in the same pass as the copy.

use crate::medium::Medium;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Strategy {
    Clone,
    OsCopy,
    Buffered,
    Chunked,
}

impl Strategy {
    pub fn parse(s: &str) -> Option<Strategy> {
        Some(match s {
            "clone" => Strategy::Clone,
            "os_copy" => Strategy::OsCopy,
            "buffered" => Strategy::Buffered,
            "chunked" => Strategy::Chunked,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Strategy::Clone => "clone",
            Strategy::OsCopy => "os_copy",
            Strategy::Buffered => "buffered",
            Strategy::Chunked => "chunked",
        }
    }

    /// Whether this strategy sees the bytes, so it can hash them during the copy.
    pub fn hashes_inline(self) -> bool {
        matches!(self, Strategy::Buffered | Strategy::Chunked)
    }
}

/// Facts about one file, known before copying it.
#[derive(Debug, Clone, Copy)]
pub struct FileFacts {
    pub size: u64,
    /// Source and destination are on the same volume, so a clone might be possible.
    pub same_volume: bool,
    /// An earlier clone attempt in this run already failed, so cloning is not available here.
    pub clone_known_unsupported: bool,
    /// Where the bytes come from and go to (SSD, spinning disk, network share, unknown).
    pub src_medium: Medium,
    pub dst_medium: Medium,
}

/// Run-wide settings the planner reads.
#[derive(Debug, Clone, Copy)]
pub struct PlanConfig {
    pub allow_clone: bool,
    pub verify: bool,
    /// Files at or above this size are candidates for parallel chunked copy.
    pub chunk_threshold: u64,
}

/// Choose how to copy one file.
pub fn choose_strategy(f: &FileFacts, c: &PlanConfig) -> Strategy {
    // Rung 1: a clone is always the cheapest move when the filesystem allows it.
    if c.allow_clone && f.same_volume && !f.clone_known_unsupported {
        return Strategy::Clone;
    }

    if f.size >= c.chunk_threshold {
        return big_file_strategy(f, c);
    }
    // Small files: let the OS do it. When verifying, hash while copying, except on Windows:
    // there our own write path is 5-8x slower than CopyFileExW for small files with Defender on
    // (bench/dev.db dev-3: ~550-900 files/s vs ~4,400), so copying with the OS and reading both
    // sides back afterwards is still much faster.
    if c.verify && !cfg!(windows) {
        Strategy::Buffered
    } else {
        Strategy::OsCopy
    }
}

/// Big files (>= chunk_threshold): pick between parallel chunks, the OS copy, or one sequential stream.
///
/// Evidence (bench/results.db, bench/dev.db; 3.65 GB movie):
///   SSD->HDD:      Chunked 88 s (41 MB/s, head thrashing) vs one stream (robocopy) 30 s.
///   SSD->same SSD: OsCopy 1.98 s, unbuffered OsCopy 2.24 s (already durable), Chunked 3.4-3.7 s.
/// On Windows, CopyFileExW already keeps several large I/Os in flight, so our own chunking
/// only adds overhead. Elsewhere chunking is kept for SSDs/network until measured there.
/// Only Chunked and Buffered can hash during the copy (`c.verify`).
fn big_file_strategy(f: &FileFacts, c: &PlanConfig) -> Strategy {
    use Medium::*;
    let seeky = |m: Medium| matches!(m, Rotational | Unknown);
    let sequential = if c.verify {
        Strategy::Buffered
    } else {
        Strategy::OsCopy
    };
    if cfg!(windows) || seeky(f.src_medium) || seeky(f.dst_medium) {
        // One long sequential stream. Unknown is treated like a spinning disk:
        // sequential is never terrible on an SSD, while parallel chunks are terrible on an HDD.
        return sequential;
    }
    // Non-Windows SSD <-> SSD and network shares: many requests in flight hide latency.
    Strategy::Chunked
}

/// Worker threads when the user did not choose. Small-file copies are limited by per-file
/// latency, but too many threads just queue on shared locks (folders, Defender).
///
/// Evidence (bench/dev.db, 18,573-file pnpm tree, SSD->same SSD, Ryzen 6c/12t, Windows + Defender):
/// - with a reopen per file to set times (dev-2): 4 threads 4.2 s, 8: 9.0 s, 16: 15.2 s;
/// - without it (v0.2e+, dev-5/6): 4: 3.8 s, 8: 3.5 s, 16: 3.5 s, 32: 13.7 s (collapse, also
///   with a shared in-order queue and with CopyFile2).
///
/// So: about two thirds of the logical CPUs, kept well under the collapse.
pub fn auto_threads(src: Medium, dst: Medium, logical_cpus: usize) -> usize {
    use Medium::*;
    let local = (logical_cpus * 2 / 3).clamp(4, 12); // 8 on a 12-thread CPU
    match (src, dst) {
        (Network, _) | (_, Network) => 16, // hide network round trips (to be swept on the NAS)
        _ => local,
    }
}

/// Upper bound for the self-tuning controller: local disks collapse past ~24 parallel copies
/// (bench FINDINGS), network shares may want more requests in flight.
pub fn max_threads(src: Medium, dst: Medium) -> usize {
    use Medium::*;
    match (src, dst) {
        (Network, _) | (_, Network) => 64,
        _ => 24,
    }
}

/// What to try next if `failed` returned an error that may be strategy-specific.
pub fn fallback(failed: Strategy, f: &FileFacts, c: &PlanConfig) -> Option<Strategy> {
    match failed {
        Strategy::Clone => Some(choose_strategy(
            &FileFacts {
                clone_known_unsupported: true,
                ..*f
            },
            c,
        )),
        Strategy::OsCopy => Some(Strategy::Buffered),
        Strategy::Chunked => Some(Strategy::Buffered),
        Strategy::Buffered => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: PlanConfig = PlanConfig {
        allow_clone: true,
        verify: false,
        chunk_threshold: 64 << 20,
    };

    fn facts(size: u64, same_volume: bool, src: Medium, dst: Medium) -> FileFacts {
        FileFacts {
            size,
            same_volume,
            clone_known_unsupported: false,
            src_medium: src,
            dst_medium: dst,
        }
    }

    #[test]
    fn clone_first_on_same_volume() {
        let f = facts(10, true, Medium::Ssd, Medium::Ssd);
        assert_eq!(choose_strategy(&f, &CFG), Strategy::Clone);
    }

    #[test]
    fn clone_fallback_never_loops_back_to_clone() {
        let f = facts(10, true, Medium::Ssd, Medium::Ssd);
        assert_ne!(fallback(Strategy::Clone, &f, &CFG), Some(Strategy::Clone));
    }

    #[test]
    fn big_files_never_chunk_on_spinning_or_unknown_disks() {
        let cfg = PlanConfig {
            allow_clone: false,
            ..CFG
        };
        for (s, d) in [
            (Medium::Ssd, Medium::Rotational),
            (Medium::Rotational, Medium::Ssd),
            (Medium::Unknown, Medium::Ssd),
        ] {
            assert_ne!(
                choose_strategy(&facts(1 << 32, false, s, d), &cfg),
                Strategy::Chunked,
                "{s:?}->{d:?}"
            );
        }
        let ssd_big = choose_strategy(&facts(1 << 32, false, Medium::Ssd, Medium::Ssd), &cfg);
        assert_eq!(
            ssd_big,
            if cfg!(windows) {
                Strategy::OsCopy
            } else {
                Strategy::Chunked
            }
        );
    }

    #[test]
    fn verify_prefers_inline_hashing() {
        let cfg = PlanConfig {
            verify: true,
            allow_clone: false,
            ..CFG
        };
        for m in [
            Medium::Ssd,
            Medium::Rotational,
            Medium::Network,
            Medium::Unknown,
        ] {
            for size in [0, 4096, 1 << 30] {
                let f = facts(size, false, m, m);
                // Windows small files: OS copy + hash both sides is faster (see choose_strategy).
                let expect_inline = !(cfg!(windows) && size < cfg.chunk_threshold);
                assert_eq!(
                    choose_strategy(&f, &cfg).hashes_inline(),
                    expect_inline,
                    "{m:?} {size}"
                );
            }
        }
    }
}
