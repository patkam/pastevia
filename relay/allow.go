package main

import (
	"encoding/hex"
	"fmt"
	"os"
	"strings"
)

func loadAllow(path string) (map[deviceID]struct{}, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	allow := map[deviceID]struct{}{}
	for n, line := range strings.Split(strings.TrimPrefix(string(data), "\ufeff"), "\n") {
		fields := strings.Fields(line)
		if len(fields) == 0 {
			continue
		}
		raw, err := hex.DecodeString(strings.ToLower(fields[0]))
		if err != nil || len(raw) != len(deviceID{}) {
			return nil, fmt.Errorf("%s: line %d: want a 64-character hex device id", path, n+1)
		}
		allow[deviceID(raw)] = struct{}{}
	}
	return allow, nil
}
