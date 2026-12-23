// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

// Package directory keeps and signs the list of one account's devices, for a
// server whose clients embed Pigeon.
package directory

import (
	"bytes"
	"crypto/mldsa"
	"errors"
	"slices"
	"time"

	"google.golang.org/protobuf/encoding/protowire"
)

const (
	signatureDomain = "pigeon.device-list.v1"
	cardVersion     = 4
	maxCardBytes    = 600
	memberIDBytes   = 48
	mailboxBytes    = 32
	maxDevices      = 8
)

var (
	ErrInvalidCard    = errors.New("not a Pigeon contact card")
	ErrTooManyDevices = errors.New("an account has at most 8 devices")
	ErrNeverPublished = errors.New("the account never had a device, so it has no list")
)

// Device is one signed-in device of the account.
type Device struct {
	MemberID []byte
	// Card is what the device uploaded, byte for byte.
	Card []byte
	// AddedVersion is the list version that put the device on the list.
	AddedVersion uint64
}

// List is what the server stores for an account. Start one with only
// Directory and Account set.
type List struct {
	Directory  string
	Account    string
	Version    uint64
	IssuedAtMS int64
	Devices    []Device
}

// Put lists the device whose card this is, or takes its new card. The same card
// again changes nothing.
func (l List) Put(card []byte, now time.Time) (List, error) {
	id, err := memberID(card)
	if err != nil {
		return l, err
	}
	next := l.next(now)
	device := Device{MemberID: id, Card: card, AddedVersion: next.Version}
	at, listed := slices.BinarySearchFunc(next.Devices, id, func(d Device, id []byte) int {
		return bytes.Compare(d.MemberID, id)
	})
	switch {
	case listed && bytes.Equal(next.Devices[at].Card, card):
		return l, nil
	case listed:
		next.Devices[at].Card = card
	case len(next.Devices) == maxDevices:
		return l, ErrTooManyDevices
	default:
		next.Devices = slices.Insert(next.Devices, at, device)
	}
	return next, nil
}

// Drop takes a device off the list. If it signs in again, Put gives it a new
// AddedVersion, which tells it that it was off the list.
func (l List) Drop(memberID []byte, now time.Time) List {
	next := l.next(now)
	next.Devices = slices.DeleteFunc(next.Devices, func(d Device) bool {
		return bytes.Equal(d.MemberID, memberID)
	})
	if len(next.Devices) == len(l.Devices) {
		return l
	}
	return next
}

func (l List) next(now time.Time) List {
	l.Version++
	l.IssuedAtMS = now.UnixMilli()
	l.Devices = slices.Clone(l.Devices)
	return l
}

// --8<-- [start:sign]

// Sign returns the bytes to store and to serve for this version. Sign a version
// once: clients take two encodings of one version for two lists.
func (l List) Sign(key *mldsa.PrivateKey) ([]byte, error) {
	if l.Version == 0 {
		return nil, ErrNeverPublished
	}
	body := l.body()
	signature, err := key.Sign(nil, signedMessage(body), &mldsa.Options{})
	if err != nil {
		return nil, err
	}
	return appendBytes(appendBytes(nil, 1, body), 2, signature), nil
}

func signedMessage(body []byte) []byte {
	return append([]byte(signatureDomain), body...)
}

// body encodes the DeviceList message of pigeon/wire/v1/person.proto.
func (l List) body() []byte {
	account := appendBytes(nil, 1, []byte(l.Directory))
	account = appendBytes(account, 2, []byte(l.Account))
	body := appendBytes(nil, 1, account)
	body = appendNumber(body, 2, l.Version)
	body = appendNumber(body, 3, uint64(l.IssuedAtMS))
	for _, device := range l.Devices {
		listed := appendBytes(nil, 1, device.Card)
		listed = appendNumber(listed, 2, device.AddedVersion)
		body = appendBytes(body, 4, listed)
	}
	return body
}

func appendBytes(to []byte, field protowire.Number, value []byte) []byte {
	return protowire.AppendBytes(protowire.AppendTag(to, field, protowire.BytesType), value)
}

func appendNumber(to []byte, field protowire.Number, value uint64) []byte {
	return protowire.AppendVarint(protowire.AppendTag(to, field, protowire.VarintType), value)
}

// --8<-- [end:sign]

// memberID reads the id a device is listed by from its card, the ContactCard
// message of pigeon/wire/v1/identity.proto. One bad card makes clients refuse
// the whole list, so it refuses a card that is clearly not one.
func memberID(card []byte) ([]byte, error) {
	if len(card) > maxCardBytes {
		return nil, ErrInvalidCard
	}
	var version uint64
	var member, mailbox []byte
	for rest := card; len(rest) > 0; {
		field, kind, tag := protowire.ConsumeTag(rest)
		if tag < 0 {
			return nil, ErrInvalidCard
		}
		size := protowire.ConsumeFieldValue(field, kind, rest[tag:])
		if size < 0 {
			return nil, ErrInvalidCard
		}
		value := rest[tag : tag+size]
		switch {
		case field == 1 && kind == protowire.VarintType:
			version, _ = protowire.ConsumeVarint(value)
		case field == 8 && kind == protowire.BytesType:
			member, _ = protowire.ConsumeBytes(value)
		case field == 9 && kind == protowire.BytesType:
			mailbox, _ = protowire.ConsumeBytes(value)
		}
		rest = rest[tag+size:]
	}
	if version != cardVersion || len(member) != memberIDBytes || len(mailbox) != mailboxBytes {
		return nil, ErrInvalidCard
	}
	return bytes.Clone(member), nil
}
