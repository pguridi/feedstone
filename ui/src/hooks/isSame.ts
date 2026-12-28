/** Whether the values of `b` are the same in `a`. */
export const isSame = <T extends object>(a: T, b: Partial<T>) =>
  (Object.keys(b) as (keyof T)[]).every((key) => Object.is(a[key], b[key]));
