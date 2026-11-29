export const PICTURE_IN_PICTURE_COPY = {
  title: "Picture in Picture",
  floatsFooter: "A video playing full screen floats over your other apps when you leave Ardia. One playing in the page floats when you tap Picture in Picture in the mini player.",
  unsupported: "Picture in Picture isn’t available on this iPhone.",
  keepsPlaying: "Keep playing in the background",
  keepsPlayingFooter: "On: videos and music keep playing when you switch tabs or leave Ardia. Off: leaving Ardia pauses them.",
  miniPlayerSection: "Mini player",
  miniPlayer: "Mini player",
  miniPlayerFooter: "Shows what’s playing when its tab isn’t on screen. Tap it to go to the tab.",
  everySpace: "Show in every space",
  everySpaceFooter: "Shows the mini player in every space, not only the one that’s playing.",
  skipLength: "Skip length",
  skipLengthFooter: "How far the skip buttons move.",
  seconds: (seconds: number) => `${seconds} seconds`,
} as const;

export const MINI_PLAYER_WORDS = {
  play: "Play",
  pause: "Pause",
  back: (seconds: number) => `Back ${seconds} seconds`,
  forward: (seconds: number) => `Forward ${seconds} seconds`,
  previous: "Previous",
  next: "Next",
  pictureInPicture: "Picture in Picture",
  leavePictureInPicture: "Back from Picture in Picture",
  close: "Close Mini Player",
  open: (title: string) => `Now playing: ${title}`,
  openHint: "Goes to its tab.",
} as const;
