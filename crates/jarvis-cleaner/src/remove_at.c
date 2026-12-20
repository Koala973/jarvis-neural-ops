// Use the target SDK's struct stat layout, including Darwin's 64-bit inode ABI.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/stat.h>
#include <unistd.h>

// Matches the Unix repr(C) FileStamp in snapshot.rs.
struct file_stamp {
    uint64_t volume, index, size;
    int64_t modified[2], changed[2];
};

int jarvis_remove_checked_at(int dir, const char *name, int trash,
                             const char *dest, const struct file_stamp *expected) {
    struct stat st;
    if (fstatat(dir, name, &st, AT_SYMLINK_NOFOLLOW) != 0)
        return -1;
#ifdef __APPLE__
    const struct timespec modified = st.st_mtimespec, changed = st.st_ctimespec;
#else
    const struct timespec modified = st.st_mtim, changed = st.st_ctim;
#endif
    if (!S_ISREG(st.st_mode) || st.st_nlink != 1 ||
        (uint64_t)st.st_dev != expected->volume || st.st_ino != expected->index ||
        (uint64_t)st.st_size != expected->size ||
        modified.tv_sec != expected->modified[0] || modified.tv_nsec != expected->modified[1] ||
        changed.tv_sec != expected->changed[0] || changed.tv_nsec != expected->changed[1]) {
        errno = ESTALE;
        return -1;
    }
    if (!dest)
        return unlinkat(dir, name, 0);
#ifdef __APPLE__
    return renameatx_np(dir, name, trash, dest, RENAME_EXCL);
#elif defined(__linux__)
    return renameat2(dir, name, trash, dest, RENAME_NOREPLACE);
#else
    (void)trash;
    errno = ENOTSUP;
    return -1;
#endif
}
