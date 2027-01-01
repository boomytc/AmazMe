#include <sys/types.h>
#include <sys/acl.h>
#include <sys/xattr.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>

// Read only the already-open descriptor. No paths, ACL principals, attribute
// values or native pointers cross this boundary.
enum { HAS_ACL = 1, FILE_INHERIT = 2, PROVENANCE = 4, OTHER_XATTR = 8 };

static int acl_bits(acl_t acl) {
    acl_entry_t entry;
    for (int i = 0; i <= ACL_MAX_ENTRIES; ++i) {
        errno = 0;
        if (acl_get_entry(acl, i ? ACL_NEXT_ENTRY : ACL_FIRST_ENTRY, &entry) != 0) {
            // Darwin reports EINVAL on advancing past the final entry.
            return i && errno == EINVAL ? HAS_ACL : -1;
        }
        acl_flagset_t flags;
        if (acl_get_flagset_np(entry, &flags) != 0) return -1;
        int inherit = acl_get_flag_np(flags, ACL_ENTRY_FILE_INHERIT);
        if (inherit < 0) return -1;
        if (inherit) return HAS_ACL | FILE_INHERIT;
    }
    return -1;
}

int32_t amazme_rewind_metadata(int32_t fd) {
    int bits = 0;
    errno = 0;
    acl_t acl = acl_get_fd_np(fd, ACL_TYPE_EXTENDED);
    if (acl) {
        bits = acl_bits(acl);
        if (acl_free(acl) != 0 || bits < 0) return -1;
    } else if (errno != ENOENT) {
        return -1;
    }
    // flistxattr returns NUL-separated names. A larger list cannot be
    // empty or consist solely of the system's provenance tag.
    static const char provenance[] = "com.apple.provenance";
    char names[sizeof(provenance)];
    ssize_t n = flistxattr(fd, names, sizeof(names), 0);
    if (n < 0) return errno == ERANGE ? bits | OTHER_XATTR : -1;
    if (n == 0) return bits;
    if ((size_t)n == sizeof(names) && memcmp(names, provenance, sizeof(names)) == 0) return bits | PROVENANCE;
    return bits | OTHER_XATTR;
}
