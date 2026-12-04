import Foundation

public enum ColorHex {
  public static func byte(_ channel: Double) -> Int {
    guard !channel.isNaN else { return 0 }
    return Int((min(max(channel, 0), 1) * 255).rounded())
  }

  public static func string(red: Double, green: Double, blue: Double) -> String {
    String(format: "#%02X%02X%02X", byte(red), byte(green), byte(blue))
  }
}
