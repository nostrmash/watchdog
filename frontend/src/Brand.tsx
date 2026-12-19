export function Brand({ kind }: { kind: "lockup" | "compact" | "mark" }) {
  const file = kind;
  return (
    <span className={"brand brand-" + kind} aria-hidden="true">
      <img className="theme-dark-only" src={"/assets/v1/" + file + "-dark.svg"} alt="" />
      <img className="theme-light-only" src={"/assets/v1/" + file + "-light.svg"} alt="" />
    </span>
  );
}
