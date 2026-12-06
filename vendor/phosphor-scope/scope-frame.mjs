// Reference entry point for the Rust port: one frame of the original piece at
// time t (seconds), as { text, color } — exactly what the piece returns.
// The piece is stateless per frame (it clears its grid and buffers each call),
// so a fresh create() per call gives the same frame as a long-running player.
import create from "./pieces/phosphor-scope-xy.js";

export function frame(t) {
  return create()(t);
}
