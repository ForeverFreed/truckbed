// hls.js ships its light build (no alternate audio/subtitle/EME support, which the player
// doesn't use) without type declarations; it has the same API as the full build.
declare module "hls.js/light" {
  export { default } from "hls.js";
  export * from "hls.js";
}
