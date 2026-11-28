/** An app-wide singleton accessor: `make` runs on the first call, and every call returns that one
 *  instance. `singletonScope.test.ts` learns every accessor from `= lazy(`. */
export function lazy<T>(make: () => T): () => T {
	let instance: T | undefined;
	return () => (instance ??= make());
}
