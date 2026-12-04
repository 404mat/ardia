#include "ardia/win/media.h"

#include <string>

#include "ardia/win/host.h"
#include "ardia/win/tab_state.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_window_manager.h"
#include "content/public/browser/web_contents.h"

namespace ardia_win {
namespace {

class MediaObserver : public PictureInPictureWindowManager::Observer {
 public:
  void Start() {
    if (!observation_.IsObserving()) observation_.Observe(PictureInPictureWindowManager::GetInstance());
  }
  void Stop() {
    observation_.Reset();
    opener_ = nullptr;
  }
 private:
  void Report(bool active) {
    auto* state = opener_ ? TabState::FromWebContents(opener_.get()) : nullptr;
    if (state && !state->key().empty()) {
      state->NotePictureInPicture(active, kind_, !Host::Get()->Shows(state->key()));
    }
  }
  void OnEnterPictureInPicture() override {
    auto* manager = PictureInPictureWindowManager::GetInstance();
    auto* opener = manager->GetWebContents();
    if (opener_ && opener_.get() != opener) Report(false);
    opener_ = opener ? opener->GetWeakPtr() : nullptr;
    kind_ = manager->GetChildWebContents() ? "document" : "video";
    Report(true);
  }
  void OnExitPictureInPicture() override {
    Report(false);
    opener_ = nullptr;
  }

  base::WeakPtr<content::WebContents> opener_;
  std::string kind_;
  base::ScopedObservation<PictureInPictureWindowManager, PictureInPictureWindowManager::Observer> observation_{this};
};

MediaObserver& Observer() {
  static base::NoDestructor<MediaObserver> observer;
  return *observer;
}

}

void StartMediaObserver() { Observer().Start(); }
void StopMediaObserver() { Observer().Stop(); }

}
