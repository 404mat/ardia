#ifndef ARDIA_CORE_RENDERER_AC_PICTURE_IN_PICTURE_SCRIPTS_H_
#define ARDIA_CORE_RENDERER_AC_PICTURE_IN_PICTURE_SCRIPTS_H_

#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>

namespace ardiacore {

inline constexpr size_t kMaxPictureInPictureCandidates = 8;

std::string HasPictureInPictureCandidateScript();
std::string PictureInPictureForUserScript(uint64_t search);
std::string ForgetPictureInPictureTriesScript(std::optional<uint64_t> search);
std::string TakeOpenedPictureInPictureWindowScript(uint64_t search);

}

#endif
