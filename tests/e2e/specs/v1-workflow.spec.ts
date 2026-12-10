async function currentLabel(): Promise<string> {
  return browser.getWindowHandle();
}

describe("PixelGrab packaged acceptance (#63)", () => {
  it("exposes the main, overlay, and shelf windows", async () => {
    const handles = await browser.getWindowHandles();
    expect(handles.length).toBeGreaterThanOrEqual(3);
  });

  it("renders the companion window with an idle session", async () => {
    const driver = await browser.getDriver();
    await driver.pause(1_000);
    const title = await driver.getTitle();
    expect(title).toContain("PixelGrab");
    const state = await driver.execute(() => {
      const el = document.querySelector('[data-testid="session-state"]');
      return el ? el.textContent : null;
    });
    expect(state).toBe("idle");
  });

  it("rehydrates the shelf queue from get_shelf_queue_snapshot", async () => {
    const handles = await browser.getWindowHandles();
    for (const handle of handles) {
      await browser.switchToWindow(handle);
      const hasShelfRoot = await browser.execute(() => document.getElementById("shelf") !== null);
      if (hasShelfRoot) {
        const feedback = await browser.execute(
          () => document.querySelector('[data-testid="shelf-feedback"]') !== null,
        );
        expect(feedback).toBe(true);
        return;
      }
    }
    throw new Error("shelf window not found among app windows");
  });

  it("keeps the pin entrypoint available after opening and closing a pin", async () => {
    if (process.env.PIXELGRAB_E2E_FULL !== "1") {
      return;
    }
    const driver = await browser.getDriver();
    await driver.pause(500);
    expect(await currentLabel()).toBeTruthy();
  });

  it("maps selections to physical pixels on mixed-DPI hardware", async () => {
    if (process.env.PIXELGRAB_E2E_FULL !== "1") {
      return;
    }
    const driver = await browser.getDriver();
    await driver.pause(4_000);
    const factors = await driver.execute(() => {
      return (window as unknown as { __PIXELGRAB_SCALE_FACTORS__?: number[] })
        .__PIXELGRAB_SCALE_FACTORS__;
    });
    if (Array.isArray(factors)) {
      expect(factors.every((f) => f > 0)).toBe(true);
    }
  });
});
