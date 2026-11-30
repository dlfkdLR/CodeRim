import Darwin
import Foundation

// All files and the temporary root supplied in the compiled fixture are private to this process.
let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let path = root.appendingPathComponent("original")
let original = Data("old generation".utf8)
try original.write(to: path)
let input = try FileHandle(forUpdating: path)
let fd = input.fileDescriptor
var saved = stat()
precondition(fstat(fd, &saved) == 0)
let capture: () -> SourceReadSnapshot? = { SourceReadSnapshot.capture(descriptor: fd, metadata: saved) }
var held = capture()
precondition(held != nil)
let clone = held!.handle.fileDescriptor
var copy = stat()
precondition(fstat(clone, &copy) == 0 && copy.st_nlink == 0 && copy.st_size == saved.st_size)
precondition(fcntl(clone, F_GETFL) & O_ACCMODE == O_RDONLY && fcntl(clone, F_GETFD) & FD_CLOEXEC != 0)
var modified = saved
modified.st_mtimespec.tv_nsec ^= 1
precondition(!held!.accepts(modified))
precondition(SourceReadSnapshot.capture(descriptor: fd, metadata: modified) == nil)
modified.st_size += 1
precondition(held!.accepts(modified))
modified.st_ino ^= 1
precondition(!held!.accepts(modified))

try input.seekToEnd()
try input.write(contentsOf: Data(" plus a new tail".utf8))
let frozen = try held!.handle.readToEnd()
precondition(frozen == original)
held = nil
precondition(fcntl(clone, F_GETFD) == -1 && errno == EBADF)
try FileManager.default.removeItem(at: path)
precondition(fstat(fd, &saved) == 0 && saved.st_nlink == 0)
precondition(capture() != nil)

// The clone operation can still succeed when the process has no free file descriptor.
var oldLimit = rlimit()
precondition(getrlimit(RLIMIT_NOFILE, &oldLimit) == 0)
var smaller = oldLimit
smaller.rlim_cur = min(oldLimit.rlim_cur, 72)
precondition(setrlimit(RLIMIT_NOFILE, &smaller) == 0)
var fillers: [Int32] = []
while true {
    let next = dup(fd)
    if next < 0 { break }
    fillers.append(next)
}
precondition(errno == EMFILE && !fillers.isEmpty)
precondition(capture() == nil)
close(fillers.removeLast())
precondition(capture() != nil)
for descriptor in fillers { close(descriptor) }
precondition(setrlimit(RLIMIT_NOFILE, &oldLimit) == 0)
let leftovers = try FileManager.default.contentsOfDirectory(atPath: root.path).filter { $0.hasPrefix("CodeRimRead-") }
#if CODERIM_RUST_ACCOUNTING
precondition(leftovers.isEmpty)
#endif
try input.close()
print("frozen generation, descriptor flags, unlinked input, exhausted and single-spare reads passed; temporary directories:", leftovers.count)

