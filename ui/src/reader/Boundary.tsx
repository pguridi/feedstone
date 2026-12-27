import { Component, type ReactNode } from "react";

type Props = { content: unknown; fallback: ReactNode; children: ReactNode };

/** Shows `fallback` when `content` cannot be drawn, so that the rest of the window stays. */
export class Boundary extends Component<Props, { broken: boolean }> {
  state = { broken: false };

  static getDerivedStateFromError() {
    return { broken: true };
  }

  /** Other content gets another try. */
  componentDidUpdate({ content }: Props) {
    if (this.state.broken && content !== this.props.content) this.setState({ broken: false });
  }

  render() {
    return this.state.broken ? this.props.fallback : this.props.children;
  }
}
