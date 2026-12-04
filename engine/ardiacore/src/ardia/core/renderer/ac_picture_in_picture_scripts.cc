#include "ardia/core/renderer/ac_picture_in_picture_scripts.h"

#include <string_view>

#include "base/strings/strcat.h"
#include "base/strings/string_number_conversions.h"

namespace ardiacore {

namespace {

constexpr char kCandidates[] =
    "const videos = [...document.querySelectorAll('video')].filter((v) => "
    "v.readyState > 0 && v.videoWidth > 0 && v.videoHeight > 0 && "
    "v.clientWidth * v.clientHeight > 0);";

std::string Wrapped(std::string_view body) {
  return base::StrCat({"(() => {", kCandidates, body, "})()"});
}

}

std::string HasPictureInPictureCandidateScript() {
  return Wrapped("return videos.length > 0;");
}

std::string PictureInPictureForUserScript(uint64_t search) {
  return Wrapped(base::StrCat(
      {"videos.sort((a, b) => (b.paused ? 0 : 1) - (a.paused ? 0 : 1) || "
       "b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight);"
       "const search = ",
       base::NumberToString(search),
       ";"
       "const held = globalThis.ardiaPictureInPictureTried;"
       "const tried = held?.search === search ? held.videos : new WeakSet();"
       "const entry = {search, videos: tried};"
       "globalThis.ardiaPictureInPictureTried = entry;"
       "const done = (opened) => (globalThis.ardiaPictureInPictureTried === "
       "entry && delete globalThis.ardiaPictureInPictureTried, opened);"
       "const video = videos.find((v) => !tried.has(v));"
       "if (!video) return done(null);"
       "tried.add(video);"
       "return video.requestPictureInPicture().then((window) => {"
       "if (globalThis.ardiaPictureInPictureTried !== entry) return false;"
       "(globalThis.ardiaPictureInPictureOpened ??= new Map()).set(search, "
       "window);"
       "return done(document.pictureInPictureElement === video);"
       "}, () => false);"}));
}

std::string TakeOpenedPictureInPictureWindowScript(uint64_t search) {
  return base::StrCat(
      {"(() => {"
       "const opened = globalThis.ardiaPictureInPictureOpened;"
       "const search = ",
       base::NumberToString(search),
       ";"
       "const window = opened?.get(search) ?? null;"
       "opened?.delete(search);"
       "return window;"
       "})()"});
}

std::string ForgetPictureInPictureTriesScript(std::optional<uint64_t> search) {
  if (!search) {
    return "delete globalThis.ardiaPictureInPictureTried;"
           "delete globalThis.ardiaPictureInPictureOpened;";
  }
  const std::string number = base::NumberToString(*search);
  return base::StrCat({"if (globalThis.ardiaPictureInPictureTried?.search === ",
                       number,
                       ") delete globalThis.ardiaPictureInPictureTried;"
                       "globalThis.ardiaPictureInPictureOpened?.delete(",
                       number, ");"});
}

}
