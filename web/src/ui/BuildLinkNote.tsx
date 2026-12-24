import type { BuildLink } from "../engine/buildSites";

// What to do about a link whose build could not be downloaded
export function BuildLinkNote({ link }: { link: BuildLink }) {
  return (
    <span class="error" role="alert">
      The build could not be downloaded from {link.label}.{" "}
      <a href={link.raw} target="_blank" rel="noreferrer">
        Open its code
      </a>
      , copy it and paste it here.
    </span>
  );
}
