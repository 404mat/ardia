#include <cassert>
#include <string>

#include "ardia/core/ac_icon_policy.h"

using namespace ardiacore::icon_policy;

std::array<uint8_t, 16> V6(std::initializer_list<int> head, std::initializer_list<int> tail = {}) {
  std::array<uint8_t, 16> bytes{};
  size_t at = 0;
  for (int b : head) {
    bytes[at++] = static_cast<uint8_t>(b);
  }
  at = 16 - tail.size();
  for (int b : tail) {
    bytes[at++] = static_cast<uint8_t>(b);
  }
  return bytes;
}

int main() {
  assert(PublicIPv4({8, 8, 8, 8}));
  assert(PublicIPv4({1, 1, 1, 1}));
  assert(PublicIPv4({172, 32, 0, 1}));
  assert(PublicIPv4({100, 128, 0, 1}));
  assert(!PublicIPv4({0, 0, 0, 0}));
  assert(!PublicIPv4({127, 0, 0, 1}));
  assert(!PublicIPv4({10, 1, 2, 3}));
  assert(!PublicIPv4({172, 16, 0, 1}));
  assert(!PublicIPv4({172, 31, 255, 255}));
  assert(!PublicIPv4({192, 168, 1, 1}));
  assert(!PublicIPv4({169, 254, 169, 254}));
  assert(!PublicIPv4({100, 64, 0, 1}));
  assert(!PublicIPv4({100, 127, 255, 255}));
  assert(!PublicIPv4({192, 0, 0, 1}));
  assert(!PublicIPv4({192, 0, 2, 1}));
  assert(!PublicIPv4({198, 18, 0, 1}));
  assert(!PublicIPv4({198, 51, 100, 1}));
  assert(!PublicIPv4({203, 0, 113, 1}));
  assert(!PublicIPv4({224, 0, 0, 1}));
  assert(!PublicIPv4({239, 255, 255, 250}));
  assert(!PublicIPv4({255, 255, 255, 255}));

  assert(PublicIPv6(V6({0x26, 0x06, 0x47, 0x00}, {0x11})));
  assert(PublicIPv6(V6({0x2a, 0x00, 0x14, 0x50})));
  assert(!PublicIPv6(V6({})));
  assert(!PublicIPv6(V6({}, {1})));
  assert(!PublicIPv6(V6({0xfc, 0x00})));
  assert(!PublicIPv6(V6({0xfd, 0x12})));
  assert(!PublicIPv6(V6({0xfe, 0x80})));
  assert(!PublicIPv6(V6({0xfe, 0xc0})));
  assert(!PublicIPv6(V6({0xff, 0x02}, {1})));
  assert(!PublicIPv6(V6({0x20, 0x01, 0x0d, 0xb8})));
  assert(!PublicIPv6(V6({0x20, 0x01, 0x00, 0x00})));
  assert(!PublicIPv6(V6({0x20, 0x01, 0x00, 0x10})));
  assert(!PublicIPv6(V6({}, {0xff, 0xff, 127, 0, 0, 1})));
  assert(!PublicIPv6(V6({}, {0xff, 0xff, 192, 168, 0, 1})));
  assert(PublicIPv6(V6({}, {0xff, 0xff, 8, 8, 8, 8})));
  assert(!PublicIPv6(V6({}, {10, 0, 0, 1})));
  assert(PublicIPv6(V6({0x00, 0x64, 0xff, 0x9b}, {8, 8, 4, 4})));
  assert(!PublicIPv6(V6({0x00, 0x64, 0xff, 0x9b}, {10, 0, 0, 1})));
  assert(!PublicIPv6(V6({0x00, 0x64, 0xff, 0x9b, 0x00, 0x01}, {8, 8, 4, 4})));
  assert(PublicIPv6(V6({0x20, 0x02, 8, 8, 8, 8})));
  assert(!PublicIPv6(V6({0x20, 0x02, 192, 168, 1, 1})));
  assert(!PublicIPv6(V6({0x3f, 0xff})));
  assert(!PublicIPv6(V6({0x3f, 0xff, 0x0f, 0xff}, {1})));
  assert(PublicIPv6(V6({0x3f, 0xff, 0x10, 0x00})));
  assert(PublicIPv6(V6({0x3f, 0xfe, 0xff, 0xff})));
  assert(!PublicIPv6(V6({0x40, 0x00})));

  assert(LocalHostName("localhost"));
  assert(LocalHostName("LOCALHOST."));
  assert(LocalHostName("app.localhost"));
  assert(LocalHostName("printer.local"));
  assert(LocalHostName("router"));
  assert(LocalHostName("nas.home.arpa"));
  assert(LocalHostName("wiki.corp"));
  assert(LocalHostName("service.internal"));
  assert(LocalHostName("1.0.0.127.in-addr.arpa"));
  assert(LocalHostName(""));
  assert(!LocalHostName("example.com"));
  assert(!LocalHostName("www.localhost-news.com"));
  assert(!LocalHostName("local.example.com"));
  assert(!LocalHostName("homepage.com"));

  assert(NetworkSchemeAllowed("https", false, false));
  assert(NetworkSchemeAllowed("http", false, false));
  assert(!NetworkSchemeAllowed("https", true, false));
  assert(!NetworkSchemeAllowed("https", false, true));
  assert(!NetworkSchemeAllowed("file", false, false));
  assert(!NetworkSchemeAllowed("ftp", false, false));
  assert(!NetworkSchemeAllowed("data", false, false));
  assert(!NetworkSchemeAllowed("chrome", false, false));

  assert(RasterMimeType("image/png"));
  assert(RasterMimeType("IMAGE/X-ICON"));
  assert(RasterMimeType("image/vnd.microsoft.icon"));
  assert(!RasterMimeType("image/svg+xml"));
  assert(!RasterMimeType("text/html"));
  assert(!RasterMimeType(""));

  assert(IconBodyLooksRaster(std::string("\x89PNG\r\n\x1a\n....", 12)));
  assert(IconBodyLooksRaster(std::string("\x00\x00\x01\x00\x01\x00", 6)));
  assert(IconBodyLooksRaster(std::string("\xFF\xD8\xFF\xE0", 4)));
  assert(IconBodyLooksRaster("GIF89a...."));
  assert(IconBodyLooksRaster("RIFF....WEBPVP8 "));
  assert(IconBodyLooksRaster(std::string("\x00\x00\x00\x1c" "ftypavif\x00\x00\x00\x00" "avifmif1", 28)));
  assert(!IconBodyLooksRaster("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"));
  assert(!IconBodyLooksRaster("<?xml version=\"1.0\"?><svg/>"));
  assert(!IconBodyLooksRaster("<html></html>"));
  assert(!IconBodyLooksRaster(""));
  assert(!IconBodyLooksRaster(std::string("\x00\x00\x00\x1c" "ftypheic\x00\x00\x00\x00" "mif1heic", 28)));

  assert(!IconURLLengthAllowed(0));
  assert(IconURLLengthAllowed(1));
  assert(IconURLLengthAllowed(kMaxIconURLBytes));
  assert(!IconURLLengthAllowed(kMaxIconURLBytes + 1));
  assert(kMaxIconURLBytes >= (kMaxIconBytes + 2) / 3 * 4 + 64);

  assert(ClampPixels(-1) == 0);
  assert(ClampPixels(0) == 0);
  assert(ClampPixels(1) == 1);
  assert(ClampPixels(256) == 256);
  assert(ClampPixels(513) == kMaxIconPixels);
  assert(ClampPixels(1LL << 40) == kMaxIconPixels);

  assert(DecodedSizeAllowed(1, 1));
  assert(DecodedSizeAllowed(kMaxDecodedSide, kMaxDecodedSide));
  assert(!DecodedSizeAllowed(0, 16));
  assert(!DecodedSizeAllowed(16, -1));
  assert(!DecodedSizeAllowed(kMaxDecodedSide + 1, 16));
  return 0;
}
