import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";

const shaPattern = /^[a-f0-9]{40}$/;
const versionPattern = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-rc\.([1-9]\d*))?$/;

function requireEvidence(condition, message) {
  if (!condition) throw new Error(message);
}

export function productionVersion(release, allowCandidates) {
  const match = versionPattern.exec(release.tag_name);
  if (!match || release.draft || !release.published_at || !release.immutable) return null;
  if (Boolean(match[4]) !== release.prerelease || (match[4] && !allowCandidates)) return null;
  return [
    BigInt(match[1]),
    BigInt(match[2]),
    BigInt(match[3]),
    match[4] ? 0n : 1n,
    BigInt(match[4] ?? 0),
  ];
}

export function isNewer(left, right) {
  const index = left.findIndex((value, i) => value !== right[i]);
  return index !== -1 && left[index] > right[index];
}

function github(path, pages = false) {
  const flags = pages ? ["--paginate", "--slurp"] : [];
  return JSON.parse(
    execFileSync("gh", ["api", ...flags, `repos/${process.env.GITHUB_REPOSITORY}${path}`], {
      encoding: "utf8",
      maxBuffer: 32 * 1024 * 1024,
    }),
  );
}

function resolveCommit(tag) {
  let object = github(`/git/ref/tags/${tag}`).object;
  for (let depth = 0; object.type === "tag" && depth < 8; depth += 1) {
    requireEvidence(shaPattern.test(object.sha), "Invalid annotated tag SHA");
    object = github(`/git/tags/${object.sha}`).object;
  }
  requireEvidence(
    object.type === "commit" && shaPattern.test(object.sha),
    "Release tag must resolve to a commit",
  );
  return object.sha;
}

function resolveRelease() {
  const { RELEASE_ID, ALLOW_RELEASE_CANDIDATES, GITHUB_OUTPUT, GITHUB_STEP_SUMMARY } = process.env;
  requireEvidence(/^[1-9][0-9]*$/.test(RELEASE_ID ?? ""), "Expected a published GitHub release ID");
  const release = github(`/releases/${RELEASE_ID}`);
  const allowCandidates = ALLOW_RELEASE_CANDIDATES === "true";
  const version = productionVersion(release, allowCandidates);
  requireEvidence(version, "Expected an eligible immutable published release");
  const assets = process.env.REQUIRED_RELEASE_ASSETS?.split(",") ?? [];
  for (const asset of assets) {
    requireEvidence(
      release.assets.some((entry) => entry.name === asset && entry.state === "uploaded"),
      `Published release is missing qualified asset ${asset}`,
    );
  }
  const published = github("/releases?per_page=100", true).flat();
  requireEvidence(
    !published.some((other) => {
      const next = productionVersion(other, allowCandidates);
      return next && isNewer(next, version);
    }),
    "A newer eligible release is already published",
  );

  const sha = resolveCommit(release.tag_name);
  const main = github("/git/ref/heads/main").object.sha;
  requireEvidence(shaPattern.test(main), "Could not resolve protected main");
  const { status } = github(`/compare/${sha}...${main}`);
  requireEvidence(
    status === "ahead" || status === "identical",
    "The release commit must be on main",
  );

  const checks = JSON.parse(process.env.RELEASE_CHECKS);
  for (const [workflow, names] of Object.entries(checks)) {
    const { workflow_runs } = github(
      `/actions/workflows/${workflow}/runs?branch=main&event=push&head_sha=${sha}&per_page=1`,
    );
    const run = workflow_runs[0];
    requireEvidence(
      run?.head_sha === sha && run.status === "completed",
      `Missing completed ${workflow} for ${sha}`,
    );
    const pages = github(
      `/actions/runs/${run.id}/attempts/${run.run_attempt}/jobs?per_page=100`,
      true,
    );
    const jobs = pages.flatMap((page) => page.jobs);
    for (const name of names) {
      requireEvidence(
        jobs.some((job) => job.name === name && job.conclusion === "success"),
        `Required job ${name} did not pass for ${sha}`,
      );
    }
  }

  appendFileSync(GITHUB_OUTPUT, `sha=${sha}\ntag=${release.tag_name}\n`);
  appendFileSync(
    GITHUB_STEP_SUMMARY,
    `Release [${release.tag_name}](${release.html_url}) (ID ${RELEASE_ID}), source \`${sha}\`.\n`,
  );
}

if (process.argv[2] === "--resolve") {
  try {
    resolveRelease();
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
