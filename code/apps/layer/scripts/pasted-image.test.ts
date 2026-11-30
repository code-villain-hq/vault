import { describe, expect, test } from "bun:test";
import { Reading, type PastedImage } from "../src/lib/pastedImage";

const png: PastedImage = { mimeType: "image/png", data: "AAAA", url: "data:image/png;base64,AAAA" };

/** A read that ends only when the test says so, as a large screenshot's does. */
function slowRead() {
  let finish = (_: PastedImage) => {};
  const read = () => new Promise<PastedImage>((resolve) => (finish = resolve));
  return { read, finish: (img: PastedImage) => finish(img) };
}

describe("images still being read from a paste (ACP-16)", () => {
  test("a message sent while an image is still being read waits for it and takes it", async () => {
    const reading = new Reading();
    const slow = slowRead();
    void reading.start([new File([], "shot.png")], slow.read);
    const sending = reading.rest();
    slow.finish(png);
    expect(await sending).toEqual([png]);
  });

  test("once a read has ended it is not waited for or sent again", async () => {
    const reading = new Reading();
    await reading.start([new File([], "shot.png")], async () => png);
    expect(await reading.rest()).toEqual([]);
  });

  test("a read that fails gives nothing and does not stop the message", async () => {
    const reading = new Reading();
    const failed = reading.start([new File([], "shot.tiff")], async () => {
      throw new Error("could not read the image/tiff image");
    });
    failed.catch(() => {});
    expect(await reading.rest()).toEqual([]);
  });
});
