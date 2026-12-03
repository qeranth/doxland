@use('App\Core\Data\PasteMeta')
@use('App\View\CodeTable')
@use('App\View\Format')
@use('App\View\Reactions')
@use('App\View\ScrollBox')
@use('App\View\When')
@extends('layouts.site')
@inject('locales', 'App\Support\I18n\Locales')

@section('title', Format::title($paste).' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'pastes'])
@php
    $open = $paste->status !== 'deleted';
    $canHide = $paste->status === 'active';
    $canRemove = in_array($paste->status, ['active', 'hidden'], true);
    $canRestore = in_array($paste->status, ['hidden', 'removed'], true);
    $canPin = $paste->status === 'active' && $paste->visibility === 'public';
    $tombstone = $paste->tombstoneReason !== null && in_array($paste->tombstoneReason, PasteMeta::TOMBSTONE_REASONS, true)
        ? __('admin.pastes.tombstones.'.$paste->tombstoneReason)
        : $paste->tombstoneReason;
    $pasteLocale = $paste->lang !== null ? $locales->find($paste->lang) : null;
@endphp
<h3><bdi dir="auto">{{ Format::title($paste) === '' ? __('community.inbox.untitled') : Format::title($paste) }}</bdi></h3>
<p class="adm-summary">@if ($paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" :rank="$paste->ownerRank" context="admin" />@else<span class="meta">{{ __('admin.common.anonymous') }}</span>@endif · @include('admin.partials.paste-status', ['status' => $paste->status]) · {{ __('public.visibility.'.$paste->visibility) }} · {{ trans_choice('admin.pastes.line_count', $paste->lineCount, ['count' => Format::number($paste->lineCount)]) }} · {{ When::html($paste->createdAt) }} <code class="meta">{{ $paste->id }}</code>@if ($open) <a href="{{ route('paste.show', ['id' => $paste->id]) }}">[&nbsp;{{ __('admin.decide.open_paste') }}&nbsp;]</a>@endif</p>
<h3>{{ __('admin.pastes.preview') }}</h3>
<p class="hint">{{ __('admin.pastes.preview_hint') }}</p>
@if ($detail->preview === null)
<p class="meta">{{ __('admin.pastes.preview_none') }}</p>
@elseif ($detail->preview->content === null)
<p class="meta">{{ __('admin.pastes.preview_encrypted') }}</p>
@else
<div class="code" dir="ltr"{{ ScrollBox::attrs() }}>{{ CodeTable::render($detail->preview->content) }}</div>
@if ($detail->preview->content->truncated)
<p class="meta">{{ __('admin.pastes.preview_truncated') }}</p>
@endif
@endif

@if ($open)
<fieldset class="zone" id="moderate">
<legend><h3>{{ __('admin.pastes.actions') }}</h3></legend>
<p class="hint">{{ __('admin.pastes.moderate_hint') }}</p>
<form method="post" action="{{ route('admin.pastes.moderate', ['id' => $paste->id, 'action' => $canHide ? 'hide' : 'restore']) }}" class="pform">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'moderate'])
<div class="after acts">
@if ($canHide)
<x-button formaction="{{ route('admin.pastes.moderate', ['id' => $paste->id, 'action' => 'hide']) }}" data-confirm="{{ __('admin.pastes.confirm_hide', ['id' => $paste->id]) }}">{{ __('admin.pastes.hide') }}</x-button>
@endif
@if ($canRemove)
<x-button danger formaction="{{ route('admin.pastes.moderate', ['id' => $paste->id, 'action' => 'remove']) }}" data-confirm="{{ __('admin.pastes.confirm_remove', ['id' => $paste->id]) }}">{{ __('admin.pastes.remove') }}</x-button>
@endif
@if ($canRestore)
<x-button formaction="{{ route('admin.pastes.moderate', ['id' => $paste->id, 'action' => 'restore']) }}" data-confirm="{{ __('admin.pastes.confirm_restore', ['id' => $paste->id]) }}">{{ __('admin.pastes.restore') }}</x-button>
@endif
</div>
</div>
</form>
@include('admin.pastes.partials.channel', ['part' => 'form'])
@if ($canPin || $paste->pinned)
<form method="post" action="{{ route($paste->pinned ? 'admin.pastes.unpin' : 'admin.pastes.pin', ['id' => $paste->id]) }}" class="pform">
@csrf
<div class="fields">
<span class="label">{{ __('admin.pastes.fields.pinned') }}</span>
<div class="ctl acts"><span>{{ $paste->pinned ? __('admin.common.yes') : __('admin.common.no') }}</span><x-button>{{ $paste->pinned ? __('admin.pastes.unpin') : __('admin.pastes.pin') }}</x-button></div>
</div>
</form>
@endif
</fieldset>
@if (($isAdmin ?? false) === true)
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.pastes.admin_actions') }}</h3></legend>
<p class="hint">{{ __('admin.pastes.admin_hint') }}</p>
<form method="post" action="{{ route('admin.pastes.purge', ['id' => $paste->id]) }}" class="pform">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'admin'])
@if ($paste->hasCreatorIp === true)
<label for="expires">{{ __('admin.pastes.expires') }}</label>
<div class="ctl">
<span class="select"><select id="expires" name="expires" aria-describedby="expires-hint">
@foreach ($expiries as $expiry)
<option value="{{ $expiry }}">{{ __('admin.pastes.expiries.'.$expiry) }}</option>
@endforeach
</select></span>
<span class="hint" id="expires-hint">{{ __('admin.pastes.expires_hint') }}</span>
</div>
@endif
<div class="after acts">
<x-button danger formaction="{{ route('admin.pastes.purge', ['id' => $paste->id]) }}" data-confirm="{{ __('admin.pastes.confirm_purge', ['id' => $paste->id]) }}">{{ __('admin.pastes.purge') }}</x-button>
@if ($paste->blobHash !== null)
<x-button danger formaction="{{ route('admin.pastes.block', ['id' => $paste->id]) }}" data-confirm="{{ __('admin.pastes.confirm_block', ['id' => $paste->id]) }}">{{ __('admin.pastes.block') }}</x-button>
@endif
@if ($paste->hasCreatorIp === true)
<x-button danger formaction="{{ route('admin.pastes.ban_creator', ['id' => $paste->id]) }}" data-confirm="{{ __('admin.pastes.confirm_ban', ['id' => $paste->id]) }}">{{ __('admin.pastes.ban_creator') }}</x-button>
@endif
</div>
</div>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
</form>
</fieldset>
@endif
@else
<p class="meta" id="moderate">{{ __('admin.pastes.deleted_hint') }}</p>
@endif
<details class="more adm-props">
<summary>[&nbsp;{{ __('admin.pastes.properties') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<x-table :caption="__('admin.pastes.meta')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.pastes.columns.title') }}</th><td><bdi>{{ Format::title($paste) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.author') }}</th><td>@if ($paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" :rank="$paste->ownerRank" context="admin" />@else<span class="meta">{{ __('admin.common.anonymous') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.status') }}</th><td>@include('admin.partials.paste-status', ['status' => $paste->status])@if ($tombstone !== null) <span class="meta">· {{ __('admin.pastes.fields.tombstone') }}:</span> {{ $tombstone }}@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.visibility') }}</th><td>{{ __('public.visibility.'.$paste->visibility) }}</td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.syntax') }}</th><td><code>{{ $paste->syntax }}</code>@if ($paste->syntaxDetected) <span class="meta">{{ __('public.meta.auto') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.display') }}</th><td>{{ __('public.new.fields.display_'.$paste->display) }}</td></tr>
<tr><th scope="row">{{ __('admin.pastes.kind') }}</th><td><x-paste-kind :paste="$paste" /></td></tr>
<tr><th scope="row">{{ __('admin.pastes.language') }}</th><td>@if ($pasteLocale !== null)<bdi lang="{{ $pasteLocale->lang }}">{{ $pasteLocale->native }}</bdi> <code class="meta">{{ $pasteLocale->code }}</code>@elseif ($paste->lang !== null)<code class="meta">{{ $paste->lang }}</code>@else<span class="meta">-</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.direction') }}</th><td>@if ($paste->dir !== null)<code>{{ $paste->dir }}</code>@else<span class="meta">-</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.size') }}</th><td><bdi>{{ Format::size($paste->sizeBytes) }}</bdi> <span class="meta">·</span> <bdi>{{ trans_choice('admin.pastes.line_count', $paste->lineCount, ['count' => Format::number($paste->lineCount)]) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.views') }}</th><td>{{ Format::number($paste->views) }} <span class="meta">· {{ __('admin.pastes.fields.comments') }}:</span> {{ Format::number($paste->commentCount) }}</td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.created') }}</th><td><time datetime="{{ Format::iso($paste->createdAt) }}">{{ Format::timeUtc($paste->createdAt) }}</time></td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.expires') }}</th><td>@if ($paste->expiresAt !== null)<time datetime="{{ Format::iso($paste->expiresAt) }}">{{ Format::timeUtc($paste->expiresAt) }}</time>@else<span class="meta">{{ __('admin.common.never') }}</span>@endif</td></tr>
@if ($paste->statusChangedAt !== null)
<tr><th scope="row">{{ __('admin.pastes.fields.changed') }}</th><td><time datetime="{{ Format::iso($paste->statusChangedAt) }}">{{ Format::timeUtc($paste->statusChangedAt) }}</time></td></tr>
@endif
<tr><th scope="row">{{ __('admin.pastes.fields.flags') }}</th><td>@include('admin.partials.paste-props', ['paste' => $paste])</td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.revision') }}</th><td>{{ Format::number($paste->revision) }}@if ($paste->updatedAt !== null) <span class="meta">· {{ __('admin.pastes.fields.edited') }}</span> {{ Format::timeTag($paste->updatedAt) }}@endif</td></tr>
@if ($paste->forkedFromId !== null)
<tr><th scope="row">{{ __('admin.pastes.fields.forked_from') }}</th><td><a href="{{ route('admin.pastes.show', ['id' => $paste->forkedFromId]) }}"><code>{{ $paste->forkedFromId }}</code></a>@if ($paste->forkedFromRev !== null) <span class="meta">· {{ __('public.meta.revision', ['revision' => Format::number($paste->forkedFromRev)]) }}</span>@endif</td></tr>
@endif
@if ($paste->maxViews !== null)
<tr><th scope="row">{{ __('admin.pastes.fields.view_limit') }}</th><td>{{ __('admin.pastes.view_limit', ['left' => Format::number((int) $paste->viewsLeft), 'max' => Format::number($paste->maxViews)]) }}</td></tr>
@endif
<tr><th scope="row">{{ __('admin.pastes.fields.blob') }}</th><td>@if ($paste->blobHash !== null)<code class="clip" dir="ltr" title="{{ $paste->blobHash }}">{{ $paste->blobHash }}</code>@else<span class="meta">-</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.fields.creator_ip') }}</th><td>{{ $paste->hasCreatorIp === true ? __('admin.pastes.creator_ip_kept') : __('admin.pastes.creator_ip_gone') }}</td></tr>
<tr><th scope="row">{{ __('admin.pastes.discoverable') }}</th><td>@if (($paste->discoverable ?? false) === true){{ __('admin.common.yes') }}@else<span class="meta">{{ __('admin.pastes.not_discoverable') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.reactions') }}</th><td>@if (Reactions::counts($paste->reactions ?? []) !== [])<span dir="ltr">@foreach (Reactions::counts($paste->reactions ?? []) as $code => $count){{ $loop->first ? '' : '  ' }}{{ Reactions::GLYPHS[$code] }} {{ Format::number($count) }}@endforeach</span>@else<span class="meta">{{ __('admin.pastes.no_reactions') }}</span>@endif</td></tr>
@if (is_string($contestEntry ?? null))
<tr><th scope="row">{{ __('admin.pastes.contest') }}</th><td>{{ __('admin.contests.entry_states.'.$contestEntry) }}</td></tr>
@endif
</tbody>
</x-table>
@include('admin.pastes.partials.channel', ['part' => 'state'])
</div>
</details>
<h3>{{ __('admin.pastes.reports') }} ({{ Format::number(count($detail->reports)) }})</h3>
@include('admin.partials.report-rows', ['reports' => $detail->reports])

<h3>{{ __('admin.pastes.flags') }} ({{ Format::number(count($detail->flags)) }})</h3>
@include('admin.partials.flag-rows', ['flags' => $detail->flags])

@if ($detail->appeal !== null)
<h3>{{ __('admin.pastes.appeal') }}</h3>
<p><a href="{{ route('admin.appeals.show', ['uuid' => $detail->appeal->id]) }}"><code title="{{ $detail->appeal->id }}">{{ substr($detail->appeal->id, -8) }}</code></a> <span @class(['tag-danger' => $detail->appeal->status === 'open'])>[{{ __('admin.appeals.statuses.'.$detail->appeal->status) }}]</span> <span class="meta">· {{ Format::timeTag($detail->appeal->createdAt) }}</span></p>
@endif

<h3 id="revisions">{{ __('admin.revisions.title') }} ({{ Format::number(count($detail->revisions)) }})</h3>
@include('admin.partials.revisions', ['revisions' => $detail->revisions, 'paste' => $paste, 'open' => $open])

<h3>{{ __('admin.pastes.comments') }} ({{ Format::number(count($comments)) }})</h3>
@forelse ($comments as $comment)
<article class="comment mod-comment" aria-labelledby="comment-{{ $loop->iteration }}-head">
<div class="comment-head" id="comment-{{ $loop->iteration }}-head"><x-name :user="$comment->authorRef ?? null" :name="$comment->authorName" :rank="$comment->authorRank" context="admin" /><span>· <time datetime="{{ Format::iso($comment->createdAt) }}">{{ Format::timeUtc($comment->createdAt) }}</time></span>@if ($comment->status === 'hidden')<span class="tag-danger">[{{ __('admin.pastes.comment_hidden') }}]</span>@endif</div>
<div class="comment-body" dir="auto">{{ $comment->body }}</div>
<form method="post" action="{{ route('admin.comments.moderate', ['uuid' => $comment->id, 'action' => $comment->status === 'visible' ? 'hide' : 'restore']) }}" class="inline-act">
@csrf
<input type="hidden" name="paste_id" value="{{ $paste->id }}">
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<input type="text" name="reason" required maxlength="500" autocomplete="off" aria-label="{{ __('admin.pastes.comment_reason_label', ['author' => $comment->authorName]) }}" placeholder="{{ __('admin.pastes.comment_reason') }}">
<label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm_short') }}</label>
@if ($comment->status === 'visible')
<x-button formaction="{{ route('admin.comments.moderate', ['uuid' => $comment->id, 'action' => 'hide']) }}" data-confirm="{{ __('admin.pastes.comment_hide_confirm', ['author' => $comment->authorName]) }}">{{ __('admin.pastes.comment_hide') }}</x-button>
@else
<x-button formaction="{{ route('admin.comments.moderate', ['uuid' => $comment->id, 'action' => 'restore']) }}" data-confirm="{{ __('admin.pastes.comment_restore_confirm', ['author' => $comment->authorName]) }}">{{ __('admin.pastes.comment_restore') }}</x-button>
@endif
<x-button danger formaction="{{ route('admin.comments.moderate', ['uuid' => $comment->id, 'action' => 'delete']) }}" data-confirm="{{ __('admin.pastes.comment_delete_confirm', ['author' => $comment->authorName]) }}">{{ __('admin.pastes.comment_delete') }}</x-button>
</form>
</article>
@empty
<p class="empty-box">{{ __('admin.pastes.no_comments') }}</p>
@endforelse

@include('admin.partials.notes', ['notes' => $detail->notes, 'noteTarget' => route('admin.pastes.notes', ['id' => $paste->id])])




</div>
@endsection
