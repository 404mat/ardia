#ifndef ARDIA_WIN_CAPTURE_H_
#define ARDIA_WIN_CAPTURE_H_

#include "ardia/win/api.h"

namespace ardia_win {

const ArdiaCaptureApi* CaptureApi();
void StartCapture();
void StopCapture();

}

#endif
