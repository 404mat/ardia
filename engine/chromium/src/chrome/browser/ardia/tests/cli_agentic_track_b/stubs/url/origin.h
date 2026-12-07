#pragma once
#include <string>
#include "url/gurl.h"

namespace url {

struct SchemeHostPort {
  std::string serialized;
  std::string Serialize() const { return serialized; }
};

class Origin {
 public:
  Origin() = default;
  static Origin Create(const GURL& url) {
    if (url.SchemeIsBlob() && url.spec().size() > 5) {
      return Create(GURL(url.spec().substr(5)));
    }
    if (url.SchemeIsFileSystem() && url.spec().size() > 11) {
      return Create(GURL(url.spec().substr(11)));
    }
    Origin o;
    if (!url.is_valid() || !url.SchemeIsHTTPOrHTTPS()) {
      o.opaque_ = true;
      return o;
    }
    const size_t auth = url.spec().find("://");
    if (auth == std::string::npos) {
      o.opaque_ = true;
      return o;
    }
    const size_t start = auth + 3;
    const size_t end = url.spec().find_first_of("/?#", start);
    std::string hostport =
        end == std::string::npos ? url.spec().substr(start) : url.spec().substr(start, end - start);
    const size_t at = hostport.find('@');
    if (at != std::string::npos) hostport = hostport.substr(at + 1);
    if (hostport.empty()) {
      o.opaque_ = true;
      return o;
    }
    o.opaque_ = false;
    o.serialized_ = url.scheme() + "://" + hostport;
    return o;
  }
  bool opaque() const { return opaque_; }
  std::string Serialize() const { return opaque_ ? "null" : serialized_; }
  SchemeHostPort GetTupleOrPrecursorTupleIfOpaque() const { return {serialized_}; }
  bool IsSameOriginWith(const Origin& other) const {
    return !opaque_ && !other.opaque_ && serialized_ == other.serialized_;
  }
  bool operator==(const Origin& other) const {
    return opaque_ == other.opaque_ && serialized_ == other.serialized_;
  }
 private:
  bool opaque_ = true;
  std::string serialized_;
};

}
