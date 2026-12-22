// node proto/gui-structure/shots.mjs OUTDIR: 3 案の画面を PNG に（web/ の puppeteer-core と google-chrome を使う）
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
const require = createRequire(new URL("../../web/package.json", import.meta.url));
const pp = require("puppeteer-core");
const out = process.argv[2], url = "file://" + fileURLToPath(new URL("index.html", import.meta.url));
const b = await pp.launch({ executablePath: process.env.CHROME || "google-chrome", args: ["--no-sandbox"], headless: true });
const p = await b.newPage();
p.on("pageerror", (e) => console.log("ERR", e.message));
const S = [["a-result","v=a&s=view&sel=spi"],["a-test","v=a&s=view&test=1"],["a-pop","v=a&s=view&pop=rate"],["a-chans","v=a&s=chans&sel=D3"],["a-capture","v=a&s=capture"],["a-popch","v=a&s=view&pop=ch"],["a-settings","v=a&s=settings&set=files"],["b-capture","v=b&s=capture"],["b-view","v=b&s=view&sel=spi&b=list"],["c-view","v=c&s=view&sel=spi&b=list"],["c-capture","v=c&s=capture"]];
for (const [w, h] of [[1366, 768], [1920, 1080]]) for (const [n, q] of S) {
  await p.setViewport({ width: w, height: h });
  await p.goto(`${url}?bare=1&${q}`);
  const over = await p.evaluate(() => [...document.querySelectorAll(".top,.seg,.side,.set main")].filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.className));
  if (over.length) console.log(n, w, "横にはみ出し", over.join());
  await p.screenshot({ path: `${out}/${n}-${w}.png` });
}
await b.close();
