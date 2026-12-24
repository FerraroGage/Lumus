import { Component, h, type ComponentType, type FunctionComponent } from "preact";

/** Skips a redraw while the props are unchanged. Long chats redraw many times a second. */
export function memo<P extends object>(C: ComponentType<P>, same?: (a: P, b: P) => boolean): FunctionComponent<P> {
  const eq = same ?? ((a: P, b: P) => Object.keys({ ...a, ...b }).every((k) => a[k as keyof P] === b[k as keyof P]));
  class Memo extends Component<P> {
    shouldComponentUpdate(next: P) {
      return !eq(this.props as P, next);
    }
    render() {
      return h(C as FunctionComponent<P>, this.props as P);
    }
  }
  return Memo as unknown as FunctionComponent<P>;
}
