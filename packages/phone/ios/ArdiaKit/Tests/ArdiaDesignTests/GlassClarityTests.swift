import ArdiaDesign
import Foundation
import Metal
import Testing

struct GlassClarityTests {
  private static let style = GlassFrostStyle.glass
  private static let steps = (0...100).map { Double($0) / 100 }
  private static let screenScale = 3.0

  private static func reads(_ glass: [Double], dark: Bool) -> Double {
    let ink = dark ? LiquidGlassRules.lightInk : LiquidGlassRules.darkInk
    return LiquidGlassRules.contrast(LiquidGlassRules.text(ink, over: (glass[0], glass[1], glass[2])), luminance(glass))
  }

  private static func luminance(_ color: [Double]) -> Double {
    LiquidGlassRules.luminance(red: color[0], green: color[1], blue: color[2])
  }

  private static func hue(_ color: [Double]) -> Double {
    let most = color.max()!
    let least = color.min()!
    let spread = most - least
    guard spread > 0 else { return 0 }
    let degrees: Double
    if most == color[0] {
      degrees = 60 * ((color[1] - color[2]) / spread).truncatingRemainder(dividingBy: 6)
    } else if most == color[1] {
      degrees = 60 * ((color[2] - color[0]) / spread + 2)
    } else {
      degrees = 60 * ((color[0] - color[1]) / spread + 4)
    }
    return degrees < 0 ? degrees + 360 : degrees
  }

  private static func captureSigmaPoints(clarity: Double, dark: Bool) -> Double {
    let blurPixels = LiquidGlassRules.steppedBlur(style.at(clarity: clarity, dark: dark).blur) * screenScale
    let frost = LiquidGlassRules.captureScale(blurPixels: blurPixels, standardPixels: style.blur * screenScale)
    let pixelsPerPoint = screenScale / frost
    return LiquidGlassRules.blurSigma(radius: blurPixels / frost) / pixelsPerPoint
  }

  private static func stripes(height: Int, sigma: Double) -> [Double] {
    let page = (0..<height).map { row in Double(row % 17) < 6 ? 0.0 : 1.0 }
    let reach = Int((sigma * 4).rounded(.up))
    let weights = (-reach...reach).map { exp(-Double($0 * $0) / (2 * sigma * sigma)) }
    let total = weights.reduce(0, +)
    return (0..<height).map { row in
      var sum = 0.0
      for (index, offset) in (-reach...reach).enumerated() {
        let at = ((row + offset) % height + height) % height
        sum += page[at] * weights[index]
      }
      return sum / total
    }
  }

  private static func render(column: [[UInt8]], width: Int, dark: Bool, clarity: Double, lens: Bool) throws -> [[Double]]? {
    guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else { return nil }
    let height = column.count
    let library = try device.makeLibrary(source: LiquidGlassShader.source, options: nil)
    let descriptor = MTLRenderPipelineDescriptor()
    descriptor.vertexFunction = library.makeFunction(name: LiquidGlassShader.vertexName)
    descriptor.fragmentFunction = library.makeFunction(name: LiquidGlassShader.fragmentName)
    descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
    let pipeline = try device.makeRenderPipelineState(descriptor: descriptor)
    var frame = LiquidGlassShader.Frame(width: Double(width), height: Double(height), scale: 1, radius: 8, live: true, lens: lens, rim: false, dark: dark, fill: style.fallback(dark: dark))
    frame.clarity = clarity
    let made = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false)
    made.usage = [.renderTarget, .shaderRead]
    made.storageMode = .shared
    let target = try #require(device.makeTexture(descriptor: made))
    let source = try #require(device.makeTexture(descriptor: MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: 1, height: height, mipmapped: false)))
    var pixels: [UInt8] = column.flatMap { (rgb: [UInt8]) -> [UInt8] in [rgb[2], rgb[1], rgb[0], 255] }
    #expect(pixels.count == 4 * height)
    source.replace(region: MTLRegionMake2D(0, 0, 1, height), mipmapLevel: 0, withBytes: &pixels, bytesPerRow: 4)
    let buffer = try #require(queue.makeCommandBuffer())
    let pass = MTLRenderPassDescriptor()
    pass.colorAttachments[0].texture = target
    pass.colorAttachments[0].loadAction = .clear
    pass.colorAttachments[0].storeAction = .store
    let encoder = try #require(buffer.makeRenderCommandEncoder(descriptor: pass))
    encoder.setRenderPipelineState(pipeline)
    frame.uniforms.withUnsafeBytes { encoder.setFragmentBytes($0.baseAddress!, length: $0.count, index: 0) }
    encoder.setFragmentTexture(source, index: 0)
    encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
    encoder.endEncoding()
    buffer.commit()
    buffer.waitUntilCompleted()
    var out = [UInt8](repeating: 0, count: 4 * width * height)
    target.getBytes(&out, bytesPerRow: 4 * width, from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0)
    let middle = width / 2
    return (0..<height).map { row in
      let at = (row * width + middle) * 4
      return [Double(out[at + 2]) / 255, Double(out[at + 1]) / 255, Double(out[at]) / 255]
    }
  }

  private static func lens(over backdrop: [UInt8], dark: Bool, clarity: Double) throws -> [Double]? {
    try render(column: Array(repeating: backdrop, count: 48), width: 120, dark: dark, clarity: clarity, lens: true)?[24]
  }

  @Test func `light at the standard clarity is today's glass, value for value`() {
    let look = Self.style.at(clarity: GlassClarity.standard, dark: false)
    #expect(look.blur == 12)
    #expect(look.saturation == 1.5)
    #expect(look.veil == GlassInk(hex: 0xFFFFFF, alpha: 0.66))
    #expect(look.frost == Self.style.tint(dark: false))
    #expect(look.dim == 1)
    #expect(!look.veilMultiplies)
    let frame = LiquidGlassShader.Frame(width: 300, height: 50, scale: 3, radius: 25, live: true, lens: true, rim: true, dark: false, fill: Self.style.fallback(dark: false))
    let values = frame.uniforms
    func value(_ uniform: LiquidGlassShader.Uniform) -> Float { values[uniform.rawValue] }
    #expect(value(.saturation) == 1.5)
    #expect(value(.frostAlpha) == Float(0.45))
    #expect(value(.frostRed) == Float(0.45))
    #expect(value(.dim) == 1)
    #expect(value(.frostFade) == 0)
    #expect(value(.ceiling) == 1)
    #expect(value(.floor) == Float(LiquidGlassRules.readableFloor))
  }

  @Test func `dark at the standard clarity keeps today's blur and cap, and dims instead of veiling grey`() {
    let look = Self.style.at(clarity: GlassClarity.standard, dark: true)
    #expect(look.blur == 12)
    #expect(look.saturation == 1.5)
    #expect(look.dim == 1)
    #expect(look.ceiling == LiquidGlassRules.readableCeiling)
    #expect(look.veilMultiplies)
    #expect(look.veil.alpha == 1 && look.veil.red == look.veil.green && look.veil.green == look.veil.blue)
    let frame = LiquidGlassShader.Frame(width: 300, height: 50, scale: 3, radius: 25, live: true, lens: true, rim: true, dark: true, fill: Self.style.fallback(dark: true))
    #expect(frame.uniforms[LiquidGlassShader.Uniform.frostFade.rawValue] == 1)
  }

  @Test func `missing, NaN and out of range values clamp`() {
    #expect(GlassClarity.clamp(nil) == 0.5)
    #expect(GlassClarity.clamp(.nan) == 0.5)
    #expect(GlassClarity.clamp(-2) == 0)
    #expect(GlassClarity.clamp(7) == 1)
    #expect(GlassClarity.clamp(.infinity) == 1)
    #expect(GlassClarity.clamp(0.3) == 0.3)
    for dark in [false, true] {
      #expect(Self.style.at(clarity: -1, dark: dark) == Self.style.at(clarity: 0, dark: dark))
      #expect(Self.style.at(clarity: 3, dark: dark) == Self.style.at(clarity: 1, dark: dark))
      #expect(Self.style.at(clarity: .nan, dark: dark) == Self.style.at(clarity: 0.5, dark: dark))
    }
  }

  @Test func `frosted to clear is monotonic and continuous in both schemes`() {
    for dark in [false, true] {
      let looks = Self.steps.map { Self.style.at(clarity: $0, dark: dark) }
      for (one, next) in zip(looks, looks.dropFirst()) {
        #expect(next.blur <= one.blur)
        #expect(next.saturation <= one.saturation)
        #expect(next.frost.alpha <= one.frost.alpha)
        #expect(next.dim >= one.dim)
        #expect(next.ceiling >= one.ceiling)
        if dark {
          #expect(next.veil.red >= one.veil.red)
          #expect(abs(next.veil.red - one.veil.red) <= 0.01)
        } else {
          #expect(next.veil.alpha <= one.veil.alpha)
          #expect(abs(next.veil.alpha - one.veil.alpha) <= 0.01)
        }
        #expect(abs(next.blur - one.blur) <= 0.25)
        #expect(abs(next.frost.alpha - one.frost.alpha) <= 0.01)
        #expect(abs(next.saturation - one.saturation) <= 0.01)
        #expect(abs(next.dim - one.dim) <= 0.01)
      }
    }
  }

  @Test func `saturation holds at 1.5 to the standard and falls to 1.1 at clear`() {
    for dark in [false, true] {
      for clarity in Self.steps where clarity <= 0.5 {
        #expect(Self.style.at(clarity: clarity, dark: dark).saturation == 1.5)
      }
      #expect(abs(Self.style.at(clarity: 0.75, dark: dark).saturation - 1.3) < 1e-9)
      #expect(abs(Self.style.at(clarity: 1, dark: dark).saturation - 1.1) < 1e-9)
    }
  }

  @Test func `frosted blurs to 20 points, and clear keeps at least 8 in light and 9 in dark`() {
    #expect(Self.style.at(clarity: 0, dark: false).blur == 20)
    #expect(Self.style.at(clarity: 0, dark: true).blur == 18)
    #expect(Self.style.at(clarity: 1, dark: false).blur == 8)
    #expect(Self.style.at(clarity: 1, dark: true).blur == 9)
    for dark in [false, true] {
      #expect(Self.steps.allSatisfy { Self.style.at(clarity: $0, dark: dark).blur >= (dark ? 9 : 8) })
    }
    let light = Self.style.at(clarity: 1, dark: false)
    #expect(abs(light.frost.alpha - 0.26) < 1e-9)
    #expect(abs(light.veil.alpha - 0.66) < 1e-9)
    #expect(abs(Self.style.at(clarity: 0, dark: false).veil.alpha - 0.82) < 1e-9)
  }

  @Test func `the rim and the edge never follow clarity`() {
    for dark in [false, true] {
      var frosted = LiquidGlassShader.Frame(width: 200, height: 50, scale: 3, radius: 25, live: true, lens: true, rim: true, dark: dark, fill: Self.style.fallback(dark: dark))
      var clear = frosted
      frosted.clarity = 0
      clear.clarity = 1
      for uniform in [LiquidGlassShader.Uniform.rimOpacity, .edgeRed, .edgeGreen, .edgeBlue, .edgeAlpha, .edgeWidth, .band, .strength, .opposite, .floor] {
        #expect(frosted.uniforms[uniform.rawValue] == clear.uniforms[uniform.rawValue], "\(uniform)")
      }
    }
  }

  @Test func `light clear glass keeps five to one over any page, the thicker clear end needing no lift`() {
    for clarity in [0, 0.25, 0.5, 0.75, 1] {
      let look = Self.style.at(clarity: clarity, dark: false)
      let veil = LiquidGlassRules.readableVeil(look.veil, dark: false)
      #expect(veil.alpha >= look.veil.alpha)
      for backdrop in Self.stripes(height: 68, sigma: Self.captureSigmaPoints(clarity: clarity, dark: false)) + [0, 0.5, 1] {
        let seen = [veil.red, veil.green, veil.blue].map { $0 * veil.alpha + backdrop * (1 - veil.alpha) }
        #expect(Self.reads(seen, dark: false) >= 4.95, "clarity \(clarity) backdrop \(backdrop)")
      }
    }
    let clear = Self.style.at(clarity: 1, dark: false).veil
    #expect(LiquidGlassRules.readableVeil(clear, dark: false) == clear)
    var thinner = clear
    thinner.alpha = 0.4
    #expect(LiquidGlassRules.readableVeil(thinner, dark: false).alpha > thinner.alpha)
  }

  @Test func `dark clear glass multiplies the page down to the cap, keeping tint hue and the text readable`() {
    let tints: [GlassInk?] = [nil, GlassInk(hex: 0xF4D7E0, alpha: 0.35), GlassInk(hex: 0xFFFFFF, alpha: 0.5), GlassInk(hex: 0x6B2D5C, alpha: 0.4), GlassInk(hex: 0x00C853, alpha: 1)]
    for clarity in [0, 0.5, 1.0] {
      let look = Self.style.at(clarity: clarity, dark: true)
      for tint in tints {
        let veil = look.multiplyVeil(tint: tint)
        #expect(veil.alpha == 1)
        #expect(LiquidGlassRules.luminance(red: veil.red, green: veil.green, blue: veil.blue) <= look.ceiling + 1e-9)
        for backdrop in [[1.0, 1, 1], [1, 0.37, 0.34], [1, 0.8, 0], [0.2, 0.78, 0.35], [0, 0, 0]] {
          let seen = zip([veil.red, veil.green, veil.blue], backdrop).map { $0 * $1 }
          #expect(Self.reads(seen, dark: true) >= (clarity <= 0.5 ? 4.95 : 4.5), "clarity \(clarity) tint \(String(describing: tint)) backdrop \(backdrop)")
        }
        if let tint, tint.alpha == 1 {
          #expect(abs(Self.hue([veil.red, veil.green, veil.blue]) - Self.hue([tint.red, tint.green, tint.blue])) < 2)
        }
      }
    }
  }

  @Test func `the lens keeps text readable over white, black and a deep route at both ends`() throws {
    for dark in [false, true] {
      for clarity in [0.0, 0.5, 1.0] {
        for backdrop: [UInt8] in [[255, 255, 255], [0, 0, 0], [122, 0, 16], [255, 204, 0]] {
          guard let shown = try Self.lens(over: backdrop, dark: dark, clarity: clarity) else { return }
          let floor = dark && clarity > 0.5 ? 4.5 : 4.9
          #expect(Self.reads(shown, dark: dark) >= floor, "dark \(dark) clarity \(clarity) backdrop \(backdrop)")
        }
      }
    }
  }

  @Test func `blurred page lines stay readable under the label, and fade to a faint ripple at clear`() throws {
    for dark in [false, true] {
      for clarity in [0.0, 0.5, 1.0] {
        let profile = Self.stripes(height: 102, sigma: Self.captureSigmaPoints(clarity: clarity, dark: dark))
        let column = profile.map { value -> [UInt8] in let byte = UInt8((value * 255).rounded()); return [byte, byte, byte] }
        guard let shown = try Self.render(column: column, width: 200, dark: dark, clarity: clarity, lens: false) else { return }
        let inside = Array(shown[17..<85])
        let floor = dark && clarity > 0.5 ? 4.5 : 4.9
        for color in inside {
          #expect(Self.reads(color, dark: dark) >= floor, "dark \(dark) clarity \(clarity) \(color)")
        }
        let lights = inside.map(Self.luminance)
        let ripple = LiquidGlassRules.contrast(lights.max()!, lights.min()!)
        #expect(ripple <= 1.35, "dark \(dark) clarity \(clarity): page lines under the glass at \(ripple) to 1")
      }
    }
  }

  @Test func `dark keeps the hue of saturated pages, and the slider dims over a bright one`() throws {
    let pages: [[UInt8]] = [[255, 59, 48], [255, 204, 0], [52, 199, 89], [255, 94, 87], [10, 132, 255]]
    for page in pages {
      let source = page.map { Double($0) / 255 }
      for clarity in [0.0, 0.5, 1.0] {
        guard let shown = try Self.lens(over: page, dark: true, clarity: clarity) else { return }
        var drift = abs(Self.hue(shown) - Self.hue(source))
        drift = min(drift, 360 - drift)
        #expect(drift <= 5, "page \(page) clarity \(clarity): hue moved \(drift)")
        #expect(Self.luminance(shown) <= Self.style.at(clarity: clarity, dark: true).ceiling + 0.01)
      }
    }
    guard let frosted = try Self.lens(over: [255, 255, 255], dark: true, clarity: 0), let standard = try Self.lens(over: [255, 255, 255], dark: true, clarity: 0.5), let clear = try Self.lens(over: [255, 255, 255], dark: true, clarity: 1) else { return }
    #expect(Self.luminance(frosted) < Self.luminance(standard) * 0.6)
    #expect(Self.luminance(clear) > Self.luminance(standard) * 1.1)
  }

  @Test func `blur steps keep the standard and bound the kernels a drag makes`() {
    #expect(LiquidGlassRules.steppedBlur(12) == 12)
    #expect(LiquidGlassRules.steppedBlur(12.2) == 12)
    #expect(LiquidGlassRules.steppedBlur(12.3) == 12.5)
    #expect(LiquidGlassRules.steppedBlur(-1) == 0)
    for dark in [false, true] {
      let stepped = Set(Self.steps.map { LiquidGlassRules.steppedBlur(Self.style.at(clarity: $0, dark: dark).blur) })
      #expect(stepped.count <= 32)
    }
  }

  @Test func `clear never captures finer than today, frosted captures coarser, and margins grow with the blur`() {
    let standard = 12.0 * 3
    #expect(LiquidGlassRules.captureScale(blurPixels: standard, standardPixels: standard) == LiquidGlassRules.frostScale(blurPixels: standard))
    #expect(LiquidGlassRules.captureScale(blurPixels: 8 * 3, standardPixels: standard) == 6)
    #expect(LiquidGlassRules.captureScale(blurPixels: 20 * 3, standardPixels: standard) == 8)
    #expect(LiquidGlassRules.captureScale(blurPixels: 8 * 2, standardPixels: 12 * 2) == 4)
    let frostedMargin = LiquidGlassRules.marginPixels(blurPixels: 20 * 3, shiftPixels: 24)
    let standardMargin = LiquidGlassRules.marginPixels(blurPixels: standard, shiftPixels: 24)
    #expect(frostedMargin > standardMargin)
    #expect(frostedMargin >= 20 * 3 * 2)
    for scale in [2.0, 3.0] {
      for blur in [8.0, 12, 20] {
        let pixels = blur * scale
        let frost = LiquidGlassRules.captureScale(blurPixels: pixels, standardPixels: 12 * scale)
        let sigmaPixels = LiquidGlassRules.blurSigma(radius: pixels / frost) * frost
        #expect(sigmaPixels * 3 <= LiquidGlassRules.marginPixels(blurPixels: pixels, shiftPixels: 0) + frost * 3, "scale \(scale) blur \(blur)")
      }
    }
  }
}
