import type { BuildLink } from "../engine/buildSites";

// What to do about a link whose site lets no other page read it
export function BuildLinkNote({ link }: { link: BuildLink }) {
  return (
    <span class="error" role="alert">
      {link.label} does not let this page download the build.{" "}
      <a href={link.raw} target="_blank" rel="noreferrer">
        Open its code
      </a>
      , copy it and paste it here.
    </span>
  );
}
