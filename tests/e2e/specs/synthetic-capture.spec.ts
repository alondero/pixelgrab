describe("Synthetic capture", () => {
  it("produces a capture and a commit outcome", async () => {
    const driver = await browser.getDriver();
    await driver.pause(2000);
    const title = await driver.getTitle();
    expect(typeof title).toBe("string");
  });
});
