import { View } from "gpui-kit";
import { v_flex } from "gpui-base";
import { Preview } from "./preview.js";

export default class PreviewCheck extends View {
  render() {
    const picture = new Preview({ sourceLabel: "fixture.svg" });
    picture.info = { kind: "image", asset: "mods/porthole/globe.svg", width: 24, height: 24, pages: 3, page: 2 };
    const text = new Preview({ sourceLabel: "fixture.log" });
    text.info = { kind: "text", pages: 1 };
    text.lines = ["one", "two"];
    return v_flex().size_full().child(picture.render()).child(text.render());
  }
}
