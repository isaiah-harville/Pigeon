// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

package directory

import (
	"bytes"
	"crypto/mldsa"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"
)

const golden = "../device-list-v1"

type hexBytes []byte

func (h *hexBytes) UnmarshalText(text []byte) (err error) {
	*h, err = hex.DecodeString(string(text))
	return err
}

type signingKey struct {
	Seed      hexBytes `json:"seed"`
	PublicKey hexBytes `json:"public_key"`
}

type goldenKeys struct {
	Directory string     `json:"directory"`
	Current   signingKey `json:"current"`
	Next      signingKey `json:"next"`
}

type goldenList struct {
	Account    string `json:"account"`
	Version    uint64 `json:"version"`
	IssuedAtMS int64  `json:"issued_at_ms"`
	Devices    []struct {
		Card         hexBytes `json:"contact_card"`
		MemberID     hexBytes `json:"member_id"`
		AddedVersion uint64   `json:"added_version"`
	} `json:"devices"`
	SignedBy  string   `json:"signed_by"`
	Body      hexBytes `json:"body"`
	Signature hexBytes `json:"deterministic_signature"`
}

func read[T any](t *testing.T, name string) T {
	t.Helper()
	var value T
	text, err := os.ReadFile(name)
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(text, &value); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return value
}

func privateKey(t *testing.T, seed []byte) *mldsa.PrivateKey {
	t.Helper()
	key, err := mldsa.NewPrivateKey(mldsa.MLDSA65(), seed)
	if err != nil {
		t.Fatal(err)
	}
	return key
}

// The Rust client's own tests accept every one of these lists, so a server that
// makes the same bytes is accepted too.
func TestSignsTheGoldenListsByteForByte(t *testing.T) {
	keys := read[goldenKeys](t, filepath.Join(golden, "keys.json"))
	names, err := filepath.Glob(filepath.Join(golden, "accepted-*.json"))
	if err != nil || len(names) == 0 {
		t.Fatalf("no golden lists in %s: %v", golden, err)
	}
	for _, name := range names {
		want := read[goldenList](t, name)
		if want.Body == nil {
			continue
		}
		t.Run(filepath.Base(name), func(t *testing.T) {
			list := List{
				Directory: keys.Directory, Account: want.Account,
				Version: want.Version, IssuedAtMS: want.IssuedAtMS,
			}
			for _, device := range want.Devices {
				id, err := memberID(device.Card)
				if err != nil || !bytes.Equal(id, device.MemberID) {
					t.Fatalf("member id %x, %v; want %x", id, err, device.MemberID)
				}
				list.Devices = append(list.Devices, Device{id, device.Card, device.AddedVersion})
			}
			if !bytes.Equal(list.body(), want.Body) {
				t.Fatalf("body\n%x\nwant\n%x", list.body(), want.Body)
			}

			signer := keys.Current
			if want.SignedBy == "next" {
				signer = keys.Next
			}
			key := privateKey(t, signer.Seed)
			if !bytes.Equal(key.PublicKey().Bytes(), signer.PublicKey) {
				t.Fatal("the seed makes another public key")
			}
			if want.Signature != nil {
				signature, err := key.SignDeterministic(signedMessage(list.body()), &mldsa.Options{})
				if err != nil || !bytes.Equal(signature, want.Signature) {
					t.Fatalf("another signature than the golden one: %v", err)
				}
			}
			signed, err := list.Sign(key)
			if err != nil {
				t.Fatal(err)
			}
			prefix := appendBytes(nil, 1, want.Body)
			signature := signed[len(signed)-mldsa.MLDSA65SignatureSize:]
			if !bytes.HasPrefix(signed, prefix) {
				t.Fatal("the signed list does not start with its body")
			}
			if !bytes.Equal(signed, appendBytes(prefix, 2, signature)) {
				t.Fatal("the signed list holds more than a body and a signature")
			}
			if err := mldsa.Verify(key.PublicKey(), signedMessage(want.Body), signature, nil); err != nil {
				t.Fatal(err)
			}
		})
	}
}

func eightCards(t *testing.T) [][]byte {
	t.Helper()
	full := read[goldenList](t, filepath.Join(golden, "accepted-eight-devices.json"))
	var cards [][]byte
	for _, device := range full.Devices {
		cards = append(cards, device.Card)
	}
	return cards
}

func put(t *testing.T, list List, card []byte) List {
	t.Helper()
	next, err := list.Put(card, time.UnixMilli(1_700_000_000_000))
	if err != nil {
		t.Fatal(err)
	}
	return next
}

func TestADeviceListedAgainGetsTheVersionThatListsItAgain(t *testing.T) {
	cards := eightCards(t)
	list := List{Directory: "Example Accounts", Account: "ada"}
	list = put(t, list, cards[1])
	list = put(t, list, cards[0])
	phone := list.Devices[0]
	if phone.AddedVersion != 2 || list.Devices[1].AddedVersion != 1 {
		t.Fatalf("devices are not sorted by member id with their versions: %+v", list)
	}

	list = list.Drop(phone.MemberID, time.UnixMilli(1_700_000_000_000))
	if list.Version != 3 || len(list.Devices) != 1 {
		t.Fatalf("dropping made version %d with %d devices", list.Version, len(list.Devices))
	}
	list = put(t, list, cards[0])
	if list.Version != 4 || list.Devices[0].AddedVersion != 4 {
		t.Fatalf("listed again at version %d as added in %d", list.Version, list.Devices[0].AddedVersion)
	}
}

func TestANewCardRaisesTheVersionAndKeepsWhenTheDeviceWasAdded(t *testing.T) {
	card := eightCards(t)[0]
	list := put(t, List{Directory: "Example Accounts", Account: "ada"}, card)
	if again := put(t, list, card); again.Version != 1 {
		t.Fatalf("the same card made version %d", again.Version)
	}
	// An unknown field stands in for any change to the card.
	changed := appendNumber(bytes.Clone(card), 100, 1)
	list = put(t, list, changed)
	if list.Version != 2 || list.Devices[0].AddedVersion != 1 || len(list.Devices) != 1 {
		t.Fatalf("a new card made %+v", list)
	}
}

func TestDroppingADeviceThatIsNotListedChangesNothing(t *testing.T) {
	list := put(t, List{Directory: "Example Accounts", Account: "ada"}, eightCards(t)[0])
	if same := list.Drop([]byte("someone else"), time.Now()); same.Version != 1 {
		t.Fatalf("made version %d", same.Version)
	}
}

func TestRefusesWhatClientsWouldRefuse(t *testing.T) {
	list := List{Directory: "Example Accounts", Account: "ada"}
	key := privateKey(t, make([]byte, mldsa.PrivateKeySize))
	if _, err := list.Sign(key); !errors.Is(err, ErrNeverPublished) {
		t.Fatalf("signed version 0: %v", err)
	}
	card := eightCards(t)[0]
	for _, bad := range [][]byte{nil, []byte("not a card"), card[:len(card)-1], make([]byte, 601)} {
		if _, err := list.Put(bad, time.Now()); !errors.Is(err, ErrInvalidCard) {
			t.Fatalf("listed %x: %v", bad, err)
		}
	}
	for _, card := range eightCards(t) {
		list = put(t, list, card)
	}
	// The same card under another member id.
	ninth := bytes.Clone(card)
	at := bytes.Index(ninth, list.Devices[0].MemberID)
	ninth[at] ^= 0xff
	if _, err := list.Put(ninth, time.Now()); !errors.Is(err, ErrTooManyDevices) {
		t.Fatalf("listed a ninth device: %v", err)
	}
}
