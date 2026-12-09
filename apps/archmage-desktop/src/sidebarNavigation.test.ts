import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const appSource = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");
const chatSource = readFileSync(new URL("./ChatHome.tsx", import.meta.url), "utf8");
const styles = readFileSync(new URL("./styles.css", import.meta.url), "utf8");
const settingsStyles = readFileSync(new URL("./settings.css", import.meta.url), "utf8");

describe("sidebar brand and navigation", () => {
  it("keeps management destinations out of the main sidebar", () => {
    expect(chatSource).toContain("智能体工作台");
    expect(chatSource).toContain("新建项目");
    expect(chatSource).toContain("新建临时对话");
    expect(chatSource).not.toContain("<Bot size={17} />智能体管理");
    expect(chatSource).not.toContain("<Share2 size={17} />能力管理");
    expect(chatSource).not.toContain("<UsersRound size={17} />团队管理");
    expect(appSource).toContain("<SettingsShell");
  });

  it("uses the approved balanced brand size", () => {
    expect(styles).toContain(".brand-mark{width:44px;height:44px");
    expect(styles).toContain(".brand strong{font-size:18px}");
    expect(styles).toContain(".brand span{font-size:12px");
  });

  it("emphasizes only the in-app wizard portrait", () => {
    expect(settingsStyles).toContain("transform: scale(1.15)");
    expect(settingsStyles).toContain("filter: contrast(1.18)");
  });
});
