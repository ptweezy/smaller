#!/usr/bin/env bash
# rustc.sh RUSTC ARGUMENT... - Cargo calls this instead of the compiler, for package.sh. Cargo gives every crate a number
#   (-C metadata), which gets into the names of its functions. It isn't the same on a PC and on a computer with an ARM CPU, so the
#   packages wouldn't be the same either. So here the crate's file takes its place, such as capi/src/lib.rs.
file=; for a; do case $a in *.rs) file=${a##*/library/};; esac; done # without the folder where Rust's own source is
args=(); for a; do case $a in metadata=*) a=metadata=$file;; esac; args+=("$a"); done
exec "${args[@]}"
