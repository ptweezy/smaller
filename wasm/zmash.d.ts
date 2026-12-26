/** raw: bare DEFLATE data. For the web's CompressionStream, the three are "deflate-raw", "deflate" and "gzip". */
export type Format = 'raw' | 'zlib' | 'gzip';

/** The `code` of the errors that `compress` and `decompress` throw if something is wrong with the data or its size */
export type ErrorCode = 'BAD_DATA' | 'TRUNCATED' | 'TOO_LARGE' | 'NO_MEMORY';

/** A Uint8Array that has its memory for itself */
export type Bytes = ReturnType<Uint8Array['slice']>;

export interface Zmash {
	/** Stores the data without compressing it */
	readonly minLevel: number;
	readonly maxLevel: number;

	/** Compresses the data as one complete stream. Without `level`, it is 6, or the highest one if that is less. */
	compress(data: Uint8Array, options?: { level?: number; format?: Format }): Bytes;

	/**
	 * Decompresses a complete stream. For gzip, these can also be several members, one after the other. It is an error if there
	 * is anything else behind the stream (BAD_DATA), or if the output has more than `maxSize` bytes (TOO_LARGE).
	 */
	decompress(data: Uint8Array, options?: { format?: Format; maxSize?: number }): Bytes;

	/** CRC-32, as in gzip. To go on with more data, pass the last result as `value`. */
	crc32(data: Uint8Array, value?: number): number;
	/** Adler-32, as in zlib. To go on with more data, pass the last result as `value`. */
	adler32(data: Uint8Array, value?: number): number;
}

/**
 * Loads zmash.wasm, which has to be beside this file. After that, all functions return their results right away, not promises.
 *
 * @param source If it is somewhere else: its address, a `Response`, its bytes, a `WebAssembly.Module`, or a promise of one of these
 */
export function load(source?: string | object): Promise<Zmash>;
