package channel

import (
	"context"
	"time"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/coreclient"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/render"
)

const getChatTimeout = 3 * time.Second

func (a *Announcer) authors(ctx context.Context, facts map[string]*coreclient.Facts) map[string]render.Author {
	out := map[string]render.Author{}
	for _, f := range facts {
		if f.Author == nil {
			continue
		}
		if _, ok := out[f.Author.UserID]; ok {
			continue
		}
		out[f.Author.UserID] = a.author(ctx, f.Author.UserID, f.Author.Username)
	}
	return out
}

func (a *Announcer) author(ctx context.Context, userID, username string) render.Author {
	profile := render.Author{Kind: render.AuthorProfile, Username: username}
	l, err := a.Links.ByUser(ctx, a.Pool, userID)
	if err != nil || l == nil || l.Hidden || l.BlockedBot {
		return profile
	}
	now := a.Now().UTC()
	if h, ok := links.ShownHandle(l, now); ok {
		return render.Author{Kind: render.AuthorHandle, Username: username, Handle: h}
	}
	if !a.refresh(ctx, l.TgUserID) {
		return profile
	}
	l, err = a.Links.ByUser(ctx, a.Pool, userID)
	if err != nil {
		return profile
	}
	if h, ok := links.ShownHandle(l, a.Now().UTC()); ok {
		return render.Author{Kind: render.AuthorHandle, Username: username, Handle: h}
	}
	return profile
}

func (a *Announcer) refresh(ctx context.Context, tgUserID int64) bool {
	cctx, cancel := context.WithTimeout(ctx, getChatTimeout)
	defer cancel()
	var chat botapi.Chat
	err := a.Bot.Call(cctx, "getChat", botapi.ChatRef{ChatID: tgUserID}, &chat)
	switch botapi.KindOf(err) {
	case botapi.KindOK:
	case botapi.KindForbidden, botapi.KindBlocked:
		if err := a.Links.SetBlocked(ctx, tgUserID); err != nil {
			a.Log.Warn("set_blocked_failed", "code", "set_blocked_failed")
		}
		return false
	default:
		return false
	}
	if chat.ID != tgUserID || chat.Type != "private" {
		return false
	}
	return a.Links.RefreshHandle(ctx, tgUserID, chat.Username) == nil
}
