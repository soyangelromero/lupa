//! Discos que deberían estar montados y no lo están. Su carpeta sigue ahí,
//! vacía, y tomarla por buena borraría del índice todo lo que contienen.

use std::path::PathBuf;

/// Puntos de montaje de `/etc/fstab` sin montar. Un disco montado a mano no
/// aparece ahí y no se puede reconocer; los que monta el escritorio no lo
/// necesitan, porque su carpeta desaparece con ellos.
#[cfg(target_os = "linux")]
pub(super) fn unmounted() -> Vec<PathBuf> {
    let read = |path| std::fs::read_to_string(path).unwrap_or_default();
    // Sin la lista de lo montado no se puede afirmar nada.
    let mounted = points(&read("/proc/self/mounts"));
    if mounted.is_empty() {
        return Vec::new();
    }
    points(&read("/etc/fstab")).into_iter().filter(|p| !mounted.contains(p)).collect()
}

#[cfg(not(target_os = "linux"))]
pub(super) fn unmounted() -> Vec<PathBuf> {
    Vec::new()
}

/// Ambos archivos comparten formato: la carpeta es el segundo campo.
#[cfg(any(target_os = "linux", test))]
fn points(table: &str) -> Vec<PathBuf> {
    table
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_whitespace().nth(1))
        .filter(|point| point.starts_with('/'))
        // Los espacios y demás van en octal.
        .map(|p| p.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\"))
        .map(PathBuf::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mount_tables() {
        let table = "# comentario /no\nUUID=1 / btrfs rw 0 0\nUUID=2 none swap sw 0 0\n\
                     UUID=3\t/mnt/Mis\\040cosas  ext4 noauto 0 0\n";
        assert_eq!(points(table), [PathBuf::from("/"), PathBuf::from("/mnt/Mis cosas")]);
    }
}
