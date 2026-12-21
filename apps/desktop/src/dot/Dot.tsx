import type { DotState } from "../lib/dot";
import type { en } from "../i18n/messages/dot";

/**
 * The blue glass Dot (V6-3). Pure markup: the state is a `data-phase` attribute and `dot.css`
 * draws it. Idle and paused are still (no animation, so no repaint while nothing happens); every
 * animation stops under `prefers-reduced-motion`.
 */
export function Dot({ state, strings, onActivate }: { state: DotState; strings: typeof en; onActivate: () => void }) {
  const name = strings.state[state];
  return (
    <div className="dock" data-phase={state}>
      <button type="button" className="orb" aria-label={strings.label(name)} title={strings.label(name)} onClick={onActivate}>
        <span className="halo" />
        <span className="sphere">
          <i className="swirl" />
          <i className="crest" />
          <i className="beam" />
          <span className="wave" aria-hidden="true">
            <i />
            <i />
            <i />
            <i />
            <i />
          </span>
        </span>
      </button>
    </div>
  );
}
