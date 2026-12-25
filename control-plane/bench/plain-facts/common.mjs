// A headless browser with a virtual passkey, kept in a file between
// scripts: the passkey's counter must keep rising, as the server checks it.
import { chromium } from "playwright-core";
import fs from "node:fs";
export const BASE = process.env.AF_BASE || "http://localhost:7082";
const CRED = process.env.AF_CRED; // a passkey credential from WebAuthn.getCredentials
export async function open() {
  const browser = await chromium.launch({ executablePath: process.env.AF_CHROME });
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, deviceScaleFactor: 1.5, colorScheme: "dark" });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  const { authenticatorId } = await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
  if (fs.existsSync(CRED)) {
    await cdp.send("WebAuthn.addCredential", { authenticatorId, credential: JSON.parse(fs.readFileSync(CRED, "utf8")) });
  }
  const saveCredential = async () => {
    const { credentials } = await cdp.send("WebAuthn.getCredentials", { authenticatorId });
    fs.writeFileSync(CRED, JSON.stringify(credentials[0]), { mode: 0o600 });
  };
  const nav = async (p, wait = 1800) => {
    await page.evaluate((p) => { history.pushState(null, "", p); dispatchEvent(new PopStateEvent("popstate")); }, p);
    await page.waitForTimeout(wait);
  };
  return { browser, page, errors, nav, saveCredential };
}
