#!/bin/sh
# The three samples over the whole history of BTC and ETH, from nothing: fetch the bars, measure, judge. No keys, no orders.
#   docker compose -f compose.demo.yml run --rm samples
# In a checkout with Rust, from the repository folder: PATH="$PWD/rust/target/release:$PATH" sh config/demo/samples.sh
# A judge that says "fail" is a result (exit code 2), not an error.
set -e
where="--venues binance,upbit --markets spot"
judge() { at-lab judge "$@" || [ $? = 2 ]; }
at-lab data --fetch $where --targets BTC,ETH --tfs 1d,4h
for x in "sma_trend 1d" "pullback 4h" "channel 1d"; do
  set -- $x
  printf '\n== %s\n' "$1"
  at-lab "$1" $where --targets BTC,ETH --tfs "$2"
  said=$(judge "$1" $where --targets BTC --tfs "$2") || { printf '%s\n' "$said"; exit 1; }      # a pipe here would hide the failure
  printf '%s\n' "$said" | tail -n 1
done
