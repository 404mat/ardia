#pragma once
class Profile;
namespace content {
class RenderFrameHost;
class WebContents;
}

inline bool& StubInspectionAllowed() {
  static bool allowed = true;
  return allowed;
}

inline bool IsInspectionAllowed(Profile*, content::WebContents*) {
  return StubInspectionAllowed();
}

inline bool IsInspectionAllowed(Profile*, content::RenderFrameHost*) {
  return StubInspectionAllowed();
}
