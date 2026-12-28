package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class CanvasTest {
    private CanvasTest() {}

    static void testATvKeepsItsDensity() {
        eq(320, Canvas.fitDensityDpi(1920, 1080, 320)); // 960 x 540 dp exactly
        eq(640, Canvas.fitDensityDpi(3840, 2160, 640));
        eq(213, Canvas.fitDensityDpi(1280, 720, 213)); // 961 x 540 dp
    }

    static void testAPhoneIsFittedByItsShortSideInEitherOrientation() {
        // Pixel 8: 1080 x 2400 at 420 dpi is 411 dp short; 540 dp needs 1080 * 160 / 540 = 320.
        eq(320, Canvas.fitDensityDpi(1080, 2400, 420));
        eq(320, Canvas.fitDensityDpi(2400, 1080, 420));
    }

    static void testANarrowDisplayIsFittedByItsLongSide() {
        // 4:3, 1440 x 1080 at 420 dpi: the long side allows 1440 * 160 / 960 = 240, the short 320.
        eq(240, Canvas.fitDensityDpi(1440, 1080, 420));
    }

    static void testATabletWithRoomKeepsItsDensity() {
        // Pixel Tablet: 2560 x 1600 at 320 dpi is 1280 x 800 dp.
        eq(320, Canvas.fitDensityDpi(1600, 2560, 320));
    }

    static void testASmallPhoneStopsAtTheLeastDensity() {
        eq(Canvas.LEAST_DPI, Canvas.fitDensityDpi(480, 800, 240));
        // Already below it: never raised.
        eq(120, Canvas.fitDensityDpi(320, 480, 120));
    }

    static void testNothingKnownKeepsTheDensity() {
        eq(420, Canvas.fitDensityDpi(0, 0, 420));
        eq(0, Canvas.fitDensityDpi(1080, 2400, 0));
    }

    static void testOnlyAPhoneOrSmallTabletHeldUprightIsNarrow() {
        eq(true, Canvas.narrow(1080, 320)); // Pixel 8 upright: 540 dp
        eq(false, Canvas.narrow(2400, 320));
        eq(true, Canvas.narrow(480, Canvas.LEAST_DPI));
        eq(true, Canvas.narrow(1200, 320)); // an 8-inch tablet upright: 600 dp
        eq(false, Canvas.narrow(1600, 320)); // Pixel Tablet upright: 800 dp
        eq(false, Canvas.narrow(1080, 240)); // 4:3, fitted by its long side: 720 dp
        eq(false, Canvas.narrow(1920, 320)); // a TV
        eq(false, Canvas.narrow(0, 320)); // not known
    }
}
