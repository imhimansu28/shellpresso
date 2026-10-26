import AppKit
let destination = CommandLine.arguments[1]
// Draw into an explicit 1024-pixel bitmap; lockFocus would use the screen's
// backing scale and silently produce a 2048-pixel image on Retina displays.
let bitmap = NSBitmapImageRep(bitmapDataPlanes:nil,pixelsWide:1024,pixelsHigh:1024,bitsPerSample:8,samplesPerPixel:4,hasAlpha:true,isPlanar:false,colorSpaceName:.deviceRGB,bytesPerRow:0,bitsPerPixel:0)!
bitmap.size = NSSize(width:1024,height:1024)
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep:bitmap)
NSColor(calibratedRed:0.22,green:0.17,blue:0.14,alpha:1).setFill()
NSBezierPath(roundedRect:NSRect(x:64,y:64,width:896,height:896),xRadius:196,yRadius:196).fill()
NSColor(calibratedRed:0.96,green:0.90,blue:0.81,alpha:1).setStroke()
let prompt = NSBezierPath(); prompt.lineWidth=44; prompt.lineCapStyle = .round; prompt.lineJoinStyle = .round
prompt.move(to:NSPoint(x:220,y:630));prompt.line(to:NSPoint(x:315,y:540));prompt.line(to:NSPoint(x:220,y:450));prompt.stroke()
let cup=NSBezierPath(roundedRect:NSRect(x:430,y:370,width:270,height:240),xRadius:52,yRadius:52);cup.lineWidth=27;cup.stroke()
let handle=NSBezierPath(ovalIn:NSRect(x:685,y:415,width:95,height:140));handle.lineWidth=27;handle.stroke()
let saucer=NSBezierPath();saucer.lineWidth=24;saucer.lineCapStyle = .round;saucer.move(to:NSPoint(x:415,y:320));saucer.line(to:NSPoint(x:745,y:320));saucer.stroke()
let steam=NSBezierPath();steam.lineWidth=22;steam.lineCapStyle = .round;steam.move(to:NSPoint(x:545,y:675));steam.curve(to:NSPoint(x:575,y:785),controlPoint1:NSPoint(x:505,y:725),controlPoint2:NSPoint(x:610,y:735));steam.stroke()
NSGraphicsContext.restoreGraphicsState()
try bitmap.representation(using:.png,properties:[:])!.write(to:URL(fileURLWithPath:destination))
