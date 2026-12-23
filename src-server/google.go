package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strings"
	"time"
)

const (
	googleAuth  = "https://accounts.google.com/o/oauth2/v2/auth"
	googleToken = "https://oauth2.googleapis.com/token"
)

var errToken = errors.New("google answer refused")

type google struct {
	id, secret, auth, token, redirect string
	http                              *http.Client
	now                               func() time.Time
}

func loadGoogle(path, origin string, timeout time.Duration) (*google, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var file struct {
		Web struct {
			ID     string `json:"client_id"`
			Secret string `json:"client_secret"`
		} `json:"web"`
	}
	if json.Unmarshal(data, &file) != nil || file.Web.ID == "" || file.Web.Secret == "" {
		return nil, fmt.Errorf("%s: want the web client file downloaded from Google", path)
	}
	return &google{
		id:       file.Web.ID,
		secret:   file.Web.Secret,
		auth:     googleAuth,
		token:    googleToken,
		redirect: origin + callbackPath,
		http: &http.Client{Timeout: timeout, CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		}},
		now: time.Now,
	}, nil
}

func secret() string {
	var raw [32]byte
	_, _ = rand.Read(raw[:])
	return base64.RawURLEncoding.EncodeToString(raw[:])
}

func (g *google) page(l login) string {
	challenge := sha256.Sum256([]byte(l.verifier))
	return g.auth + "?" + url.Values{
		"client_id":             {g.id},
		"redirect_uri":          {g.redirect},
		"response_type":         {"code"},
		"scope":                 {"openid"},
		"state":                 {l.state},
		"nonce":                 {l.nonce},
		"code_challenge":        {base64.RawURLEncoding.EncodeToString(challenge[:])},
		"code_challenge_method": {"S256"},
		"prompt":                {"select_account"},
	}.Encode()
}

func (g *google) subject(ctx context.Context, l login, code string) (string, error) {
	form := url.Values{
		"grant_type":    {"authorization_code"},
		"code":          {code},
		"client_id":     {g.id},
		"client_secret": {g.secret},
		"redirect_uri":  {g.redirect},
		"code_verifier": {l.verifier},
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, g.token, strings.NewReader(form.Encode()))
	if err != nil {
		return "", errToken
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	resp, err := g.http.Do(req)
	if err != nil {
		return "", errToken
	}
	defer resp.Body.Close()
	var body struct {
		IDToken string `json:"id_token"`
	}
	if resp.StatusCode != http.StatusOK || json.NewDecoder(io.LimitReader(resp.Body, 64<<10)).Decode(&body) != nil {
		return "", errToken
	}
	return g.check(body.IDToken, l.nonce)
}

func (g *google) check(token, nonce string) (string, error) {
	parts := strings.Split(token, ".")
	if len(parts) != 3 {
		return "", errToken
	}
	raw, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil {
		return "", errToken
	}
	var claims struct {
		Iss   string `json:"iss"`
		Aud   string `json:"aud"`
		Sub   string `json:"sub"`
		Nonce string `json:"nonce"`
		Exp   int64  `json:"exp"`
	}
	switch {
	case json.Unmarshal(raw, &claims) != nil,
		claims.Iss != "https://accounts.google.com" && claims.Iss != "accounts.google.com",
		claims.Aud != g.id,
		claims.Exp <= g.now().Unix(),
		subtle.ConstantTimeCompare([]byte(claims.Nonce), []byte(nonce)) != 1,
		claims.Sub == "" || len(claims.Sub) > 255:
		return "", errToken
	}
	return claims.Sub, nil
}
