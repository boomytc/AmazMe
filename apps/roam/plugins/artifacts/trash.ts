// Server only. The caller must authorize both the registered delivery and the
// machine's real scratch root. Never accept an arbitrary root from a client.
import { execFile } from "node:child_process";
import { promisify } from "node:util";

const execute = promisify(execFile);

// Node does not expose openat(2) or renameatx_np(2). Use Apple's isolated Python
// with POSIX dir_fd calls and libSystem, not shell interpolation or mv's fallback
// to copying/deleting. There is deliberately no environment override for Trash.
const helper = `
import ctypes, fcntl, hashlib, json, os, pwd, stat, struct, subprocess, sys, unicodedata

op, folder, name, expected = sys.argv[1:]
uid = os.getuid()
lib = ctypes.CDLL(None, use_errno=True)
flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK

def require(ok, msg='文件、权限或工作目录已变化，操作已拒绝'):
    if not ok:
        raise ValueError(msg)

def local(fd):
    # Darwin sys/mount.h __DARWIN_STRUCT_STATFS64.f_flags, MNT_LOCAL.
    buf = ctypes.create_string_buffer(4096)
    require(lib.fstatfs64(fd, buf) == 0 and struct.unpack_from('=I', buf, 64)[0] & 0x1000,
            '无法确认文件位于本机磁盘')

def exists(fd, part):
    try:
        os.stat(part, dir_fd=fd, follow_symlinks=False)
        return True
    except FileNotFoundError:
        return False

def directory(path, scratch=False):
    require(path.startswith('/'))
    d = os.open('/', flags | os.O_DIRECTORY)
    for component in path[1:].split('/'):
        require(component not in ('', '.', '..'))
        parent = d
        d = os.open(component, flags | os.O_DIRECTORY, dir_fd=parent)
        os.close(parent)
        local(d)
        if scratch:
            require(not exists(d, '.git') and not (exists(d, 'HEAD') and
                (exists(d, 'objects') or exists(d, 'refs'))), '不自动清理 Git 工作区')
    s = os.fstat(d)
    require(s.st_uid == uid and not (s.st_mode & 0o022), '目录所有者或权限不安全')
    return d

def checkdir(d, path, scratch=False):
    other = directory(path, scratch)
    require(os.path.samestat(os.fstat(other), os.fstat(d)))
    os.close(other)

def attrs(s):
    require(stat.S_ISREG(s.st_mode) and s.st_uid == uid and s.st_nlink == 1 and
        not (s.st_flags & stat.UF_HIDDEN), '仅支持当前用户的非隐藏普通文件，不支持链接')
    require(s.st_size <= 256 * 1024 * 1024, '文件超过 256 MiB，请手动管理')
    return (s.st_dev, s.st_ino, s.st_mode, s.st_gid, s.st_birthtime, s.st_size, s.st_mtime_ns, s.st_flags)

def at(d, n):
    s = os.stat(n, dir_fd=d, follow_symlinks=False)
    return attrs(s), s.st_ctime_ns

def digest(fd, d, n):
    before = at(d, n)
    def verify():
        s = os.fstat(fd)
        require((attrs(s), s.st_ctime_ns) == before == at(d, n))
    verify()
    h = hashlib.sha256()
    os.lseek(fd, 0, 0)
    remaining = before[0][5]
    while remaining:
        chunk = os.read(fd, min(remaining, 1024 * 1024))
        require(chunk)
        h.update(chunk)
        remaining -= len(chunk)
    verify()
    return before, h.hexdigest()

def move(src, a, dst, b):
    # RENAME_EXCL: no clobber and no cross-device copy.
    if lib.renameatx_np(src, os.fsencode(a), dst, os.fsencode(b), 4):
        e = ctypes.get_errno()
        raise OSError(e, os.strerror(e))

def run():
    require(uid == os.geteuid() and uid != 0, '需要本机普通用户身份')
    src = directory(folder, True)
    fcntl.flock(src, (fcntl.LOCK_EX if op == 'trash' else fcntl.LOCK_SH) | fcntl.LOCK_NB)
    initial = at(src, name)
    require(any(unicodedata.normalize('NFC', n) == unicodedata.normalize('NFC', name) for n in os.listdir(src)))
    fd = os.open(name, flags, dir_fd=src)
    fcntl.flock(fd, (fcntl.LOCK_EX if op == 'trash' else fcntl.LOCK_SH) | fcntl.LOCK_NB)
    before, content = digest(fd, src, name)
    require(initial == before)
    ss = os.fstat(src)
    record = (folder, ss.st_dev, ss.st_ino, name, before, content)
    fingerprint = hashlib.sha256(json.dumps(record, ensure_ascii=True).encode()).hexdigest()
    checkdir(src, folder, True)
    if op != 'fingerprint':
        require(fingerprint == expected, '文件在托管后发生变化，已保留原件')
    if op == 'trash':
        trash = pwd.getpwuid(uid).pw_dir + '/.Trash'
        # macOS can allow trashing a file while denying a directory handle on ~/.Trash.
        # Never enumerate Trash. Check the destination volume before moving anything.
        dst = os.lstat(trash)
        require(stat.S_ISDIR(dst.st_mode) and dst.st_uid == uid and not (dst.st_mode & 0o022)
                and dst.st_dev == ss.st_dev and not os.path.samestat(ss, dst), '仅支持本机同卷废纸篓')
        require(os.access('/usr/bin/trash', os.X_OK), '系统移入废纸篓命令不可用')
        target = os.urandom(8).hex() + '-' + name
        receipt = os.path.join(trash, target)
        checkdir(src, folder, True)
        require(before == at(src, name))
        # Reserve a unique leaf with RENAME_EXCL. Keep the original descriptor locked,
        # and use the pinned directory as the system tool's working directory.
        os.fchdir(src)
        move(src, name, src, target)
        try:
            staged, current = digest(fd, src, target)
            require(staged[0] == before[0] and current == content)
            checkdir(src, folder, True)
            require(os.path.samestat(dst, os.lstat(trash)) and staged == at(src, target))
            subprocess.run(['/usr/bin/trash', './' + target], stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
            # Only confirm the exact same inode and contents at our own destination.
            after, current = digest(fd, None, receipt)
            require(before[0] == after[0] and content == current and not exists(src, target))
        except Exception:
            if not exists(src, target):
                raise ValueError('无法核实移动结果，请检查废纸篓和工作目录：' + target)
            try:
                require(os.path.samestat(os.fstat(fd), os.lstat(target)))
                move(src, target, src, name)
            except (OSError, ValueError):
                raise ValueError('未覆盖原路径，请检查工作目录中的文件：' + target)
            raise ValueError('移动失败，已还原文件。请解除托管后重新确认')
        return {'fingerprint':fingerprint,'size':before[0][5],'receipt':receipt}
    return {'fingerprint':fingerprint,'size':before[0][5]}

try:
    print(json.dumps(run()))
except ValueError as err:
    print(json.dumps({'error':str(err)}))
except BlockingIOError:
    print(json.dumps({'error':'文件正在使用中，请稍后重试'}))
except OSError as err:
    print(json.dumps({'error':'无法安全访问文件、目录或本机废纸篓：' + str(err.strerror)}))
`;

async function owned(op: "fingerprint" | "inspect" | "trash", folder: string, name: string, expected: string) {
	if (
		process.platform !== "darwin" ||
		!/^\/.*\/scratch\/[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(folder) ||
		!name ||
		name.startsWith(".") ||
		name.trim() !== name ||
		// biome-ignore lint/suspicious/noControlCharactersInRegex: intentionally rejects control characters in filenames
		/[\x00-\x1f\x7f-\x9f/\\:\u202a-\u202e\u2066-\u2069]/u.test(name) ||
		Buffer.byteLength(name) > 230 ||
		Buffer.from(name).toString() !== name ||
		(op !== "fingerprint" && !/^[a-f0-9]{64}$/.test(expected))
	)
		throw new Error("需要本机 macOS 会话临时目录中的直接子文件和有效指纹");
	let result: { error?: string; fingerprint: string; size: number; receipt?: string };
	try {
		const { stdout } = await execute(
			"/usr/bin/python3",
			["-I", "-B", "-S", "-c", helper, op, folder, name, expected],
			{
				cwd: "/",
				env: { PATH: "/usr/bin:/bin", LANG: "en_US.UTF-8" },
				maxBuffer: 8192,
				...(op !== "trash" ? { timeout: 30000 } : {}),
			},
		);
		result = JSON.parse(stdout);
	} catch {
		throw new Error("本机 macOS 安全文件操作不可用，请检查系统 Python 3 和文件状态");
	}
	if (result.error) throw new Error(result.error);
	if (!/^[a-f0-9]{64}$/.test(result.fingerprint) || !Number.isSafeInteger(result.size))
		throw new Error("无法核实文件操作结果");
	return result;
}

export async function fingerprintOwned(folder: string, name: string): Promise<string> {
	return (await owned("fingerprint", folder, name, "")).fingerprint;
}

export async function inspectOwned(folder: string, name: string, fingerprint: string): Promise<number> {
	return (await owned("inspect", folder, name, fingerprint)).size;
}

export async function trashOwned(folder: string, name: string, fingerprint: string): Promise<string> {
	const { receipt } = await owned("trash", folder, name, fingerprint);
	if (!receipt) throw new Error("无法核实移动结果，请检查废纸篓");
	return receipt;
}
