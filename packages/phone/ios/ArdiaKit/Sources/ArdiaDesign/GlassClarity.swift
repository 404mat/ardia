import Foundation

extension GlassFrostStyle {
  public func at(clarity: Double, dark: Bool) -> GlassClarity {
    let range = dark ? GlassClarity.Range.dark : GlassClarity.Range.light
    let clarity = GlassClarity.clamp(clarity)
    let toward = clarity < GlassClarity.standard ? range.frosted : range.clear
    let share = abs(clarity - GlassClarity.standard) / GlassClarity.standard
    func mix(_ from: Double, _ to: Double) -> Double { share == 0 ? from : from + (to - from) * share }
    var frost = tint(dark: dark)
    frost.alpha = mix(frost.alpha, toward.frost)
    let dim = mix(1, toward.dim)
    let ceiling = dark ? mix(LiquidGlassRules.readableCeiling, LiquidGlassRules.readableCeiling + (LiquidGlassRules.relaxedCeiling - LiquidGlassRules.readableCeiling) * toward.relaxed) : 1
    let contrast = mix(LiquidGlassRules.readableContrast, LiquidGlassRules.readableContrast + (LiquidGlassRules.relaxedContrast - LiquidGlassRules.readableContrast) * toward.relaxed)
    var veil = clear(dark: dark)
    if dark {
      let level = pow(ceiling, 1 / 2.2) * dim
      veil = GlassInk(red: level, green: level, blue: level, alpha: 1)
    } else if let alpha = toward.veil {
      veil.alpha = mix(veil.alpha, alpha)
    }
    return GlassClarity(clarity: clarity, blur: mix(blur, toward.blur), saturation: mix(saturation, toward.saturation), frost: frost, veil: veil, veilMultiplies: dark, dim: dim, ceiling: ceiling, contrast: contrast)
  }
}

public struct GlassClarity: Equatable, Sendable {
  public static let standard = 0.5

  public var clarity: Double
  public var blur: Double
  public var saturation: Double
  public var frost: GlassInk
  public var veil: GlassInk
  public var veilMultiplies: Bool
  public var dim: Double
  public var ceiling: Double
  public var contrast: Double

  public static func clamp(_ value: Double?) -> Double {
    guard let value, !value.isNaN else { return standard }
    return min(max(value, 0), 1)
  }

  public func multiplyVeil(tint: GlassInk?) -> GlassInk {
    guard let tint, tint.alpha > 0 else { return veil }
    var made = tint.composited(over: veil)
    made.alpha = 1
    func scaled(_ shrink: Double) -> GlassInk { GlassInk(red: made.red * shrink, green: made.green * shrink, blue: made.blue * shrink, alpha: 1) }
    func reads(_ ink: GlassInk) -> Bool {
      LiquidGlassRules.contrast(LiquidGlassRules.text(LiquidGlassRules.lightInk, over: (ink.red, ink.green, ink.blue)), LiquidGlassRules.luminance(red: ink.red, green: ink.green, blue: ink.blue)) >= contrast
    }
    if reads(made) { return made }
    var low = 0.0
    var high = 1.0
    for _ in 0..<24 {
      let middle = (low + high) / 2
      if reads(scaled(middle)) { low = middle } else { high = middle }
    }
    return scaled(low)
  }

  public struct Stop: Equatable, Sendable {
    public var blur: Double
    public var saturation: Double
    public var frost: Double
    public var veil: Double?
    public var dim: Double
    public var relaxed: Double
  }

  public struct Range: Equatable, Sendable {
    public var frosted: Stop
    public var clear: Stop

    public static let light = Range(
      frosted: Stop(blur: 20, saturation: 1.5, frost: 0.62, veil: 0.82, dim: 1, relaxed: 0),
      clear: Stop(blur: 8, saturation: 1.1, frost: 0.26, veil: 0.66, dim: 1, relaxed: 0)
    )

    public static let dark = Range(
      frosted: Stop(blur: 18, saturation: 1.5, frost: 0.1, veil: nil, dim: 0.72, relaxed: 0),
      clear: Stop(blur: 9, saturation: 1.1, frost: 0.04, veil: nil, dim: 1, relaxed: 1)
    )
  }
}
