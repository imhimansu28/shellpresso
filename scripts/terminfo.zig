const std = @import("std");
pub fn main(init: std.process.Init) !void {
    var buffer: [4096]u8 = undefined;
    var out = std.Io.File.stdout().writerStreaming(init.io, &buffer);
    try @import("ghostty").ghostty.encode(&out.interface);
    try out.end();
}
