export const plateLatchAfter = (latched: boolean, shown: boolean | undefined): boolean => latched || shown === true;

export const plateLatchAfterFade = (landedShown: boolean): boolean => landedShown;

export const nativePlateShown = (shown: boolean | undefined, latched: boolean): boolean => shown === true || latched;
