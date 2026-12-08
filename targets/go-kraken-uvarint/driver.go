package main

import (
	"bufio"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"strings"
)

const theorem = "Uvarint.Amd64.Decode.result"

type integer struct {
	Int string `json:"int"`
}

type result struct {
	OK struct {
		Tuple [2]integer `json:"tuple"`
	} `json:"ok"`
}

func reply(line []byte) any {
	var req struct {
		Op      string             `json:"op"`
		Theorem string             `json:"theorem"`
		Value   map[string]*string `json:"value"`
	}
	if err := json.Unmarshal(line, &req); err != nil || req.Op != "run" || req.Theorem != theorem {
		return map[string]string{"rejected": "setup"}
	}
	s := req.Value["bytes"]
	if len(req.Value) != 1 || s == nil || len(*s)%2 != 0 || strings.ContainsAny(*s, "ABCDEF") {
		return map[string]string{"rejected": "setup"}
	}
	if len(*s) > 64 {
		return map[string]string{"rejected": "budget"}
	}
	var data [32]byte
	n, err := hex.Decode(data[:], []byte(*s))
	if err != nil {
		return map[string]string{"rejected": "setup"}
	}
	value, consumed := binary.Uvarint(data[:n])
	var out result
	out.OK.Tuple = [2]integer{{strconv.FormatUint(value, 10)}, {strconv.Itoa(consumed)}}
	return out
}

func main() {
	in := bufio.NewScanner(os.Stdin)
	out := json.NewEncoder(os.Stdout)
	for in.Scan() {
		if err := out.Encode(reply(in.Bytes())); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
	}
	if err := in.Err(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
