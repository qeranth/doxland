@use('App\View\Format')
@use('App\View\When')
@use('App\View\NameRef')
@use('Illuminate\Support\HtmlString')
@use('Illuminate\Support\Facades\Vite')
@extends('layouts.site')

@section('title', __('admin.reports.detail').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $target = $report->target();
    $reportUser = is_string($targetUser ?? null) ? $targetUser : data_get($targetUser ?? null, 'username');
    $reportUser = is_string($reportUser) ? $reportUser : null;
    $reportCrew = data_get($crew ?? null, 'tag');
    $reportCrew = is_string($reportCrew) && preg_match(NameRef::CREW_TAG, $reportCrew) === 1 ? $reportCrew : null;
    $open = $report->status === 'open';
    $pasteAlive = $paste !== null && $paste->status !== 'deleted';
    $choices = match ($target) {
        'paste' => array_merge(
            $pasteAlive && $paste->status === 'active' ? ['hide' => ['admin.decide.hide', 'admin.decide.hide_hint']] : [],
            $pasteAlive && $paste->status !== 'removed' ? ['remove' => ['admin.decide.remove', 'admin.decide.remove_hint']] : [],
        ),
        'comment' => ['hide' => ['admin.decide.hide_comment', 'admin.decide.hide_comment_hint'], 'delete' => ['admin.decide.delete_comment', 'admin.decide.delete_comment_hint']],
        'collection' => ($collection ?? null) !== null && $collection->status === 'active' ? ['hide' => ['admin.decide.hide_collection', 'admin.decide.hide_collection_hint']] : [],
        default => [],
    };
    $choices['nothing'] = ['admin.decide.nothing', 'admin.decide.nothing_hint'];
    $chosen = old('decision');
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'reports'])
<h3>{{ __('admin.reports.detail') }} <span class="meta">· @include('admin.partials.priority', ['reason' => $report->reason]) · {{ When::html($report->createdAt) }}</span></h3>
<p class="adm-summary">
@switch ($target)
@case('collection')
{{ __('admin.reports.target_collection') }}: @if (($collection ?? null) !== null)<a href="{{ route('admin.collections.show', ['id' => $collection->id]) }}"><bdi>{{ Format::cleanTitle($collection->title) }}</bdi></a> · <x-name :user="$collection->ownerRef ?? null" :name="$collection->ownerName" context="admin" /> · {{ __('admin.collections.statuses.'.$collection->status) }}@else<span class="meta">{{ __('admin.collections.gone') }}</span>@endif
@break
@case('crew')
{{ __('admin.reports.target_crew') }}: @if ($reportCrew !== null)<a href="{{ route('admin.crews.show', ['tag' => $reportCrew]) }}" dir="ltr">&lt;{{ mb_strtoupper($reportCrew) }}&gt;</a>@else<a href="{{ route('admin.crews') }}">[&nbsp;{{ __('admin.nav.crews') }}&nbsp;]</a>@endif
@break
@case('message')
{{ __('admin.reports.target_message') }}
@break
@case('user')
{{ __('admin.reports.target_user') }}: @if ($reportUser !== null)<x-name :name="$reportUser" context="admin" />@else<span class="meta">{{ __('community.inbox.deleted_account') }}</span>@endif
@break
@default
@if ($target === 'comment'){{ __('admin.reports.target_comment') }} · @elseif ($target === 'photo'){{ __('admin.reports.target_photo') }} · @endif
@if ($paste !== null)<a href="{{ route('admin.pastes.show', ['id' => $paste->id]) }}"><bdi dir="auto">{{ Format::title($paste) === '' ? __('community.inbox.untitled') : Format::title($paste) }}</bdi></a> · @if ($paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" context="admin" />@else{{ __('admin.common.anonymous') }}@endif · {{ __('public.visibility.'.$paste->visibility) }} · {{ trans_choice('admin.pastes.line_count', $paste->lineCount, ['count' => Format::number($paste->lineCount)]) }} · @include('admin.partials.paste-status', ['status' => $paste->status])@if ($pasteAlive) <a href="{{ route('paste.show', ['id' => $paste->id]) }}">[&nbsp;{{ __('admin.decide.open_paste') }}&nbsp;]</a>@endif @else<span class="meta">{{ __('admin.common.paste_gone') }}</span>@endif
@endswitch
</p>
<p class="adm-reporter meta">@if ($reporterName !== null){{ Format::rich('admin.queue.report_by', ['name' => new HtmlString('<a href="'.e(route('admin.users.show', ['username' => $reporterName])).'">[&nbsp;'.e($reporterName).'&nbsp;]</a>')]) }}@else{{ __('admin.queue.report_by_guest') }}@endif</p>
<h3>{{ __('admin.decide.reporter_wrote') }}</h3>
@if ($report->details === '')
<p class="meta">{{ __('admin.decide.nothing_written') }}</p>
@else
<blockquote class="adm-quote pre-wrap" dir="auto">{{ $report->details }}</blockquote>
@endif

@if ($target === 'message' && ($evidence ?? null) instanceof HtmlString)
<h3>{{ __('admin.reports.target_message') }}</h3>
<noscript><p class="notice notice-error">[!] {{ __('admin.reports.review_nojs') }}</p></noscript>
<ol class="dm-thread" data-dm-evidence data-verified="{{ __('admin.reports.verified') }}" data-unverified="{{ __('admin.reports.unverified') }}"></ol>
<script type="application/json" id="doxland-dm-evidence" nonce="{{ Vite::cspNonce() }}">{{ $evidence }}</script>
@endif
@if ($target === 'photo')
@if (($reviewPhoto ?? null) instanceof HtmlString)
<h3>{{ __('admin.reports.review_title') }}</h3>
<noscript><p class="notice notice-error">[!] {{ __('admin.reports.review_nojs') }}</p></noscript>
<div class="adm-photo-view" data-review-photo><p class="ph-panel meta">{{ __('admin.reports.review_text') }}</p></div>
<script type="application/json" id="doxland-review-photo" nonce="{{ Vite::cspNonce() }}">{{ $reviewPhoto }}</script>
@else
<p class="hint"><a href="{{ route('admin.photos') }}">[&nbsp;{{ __('admin.nav.photos') }}&nbsp;]</a></p>
@endif
@endif
@if ($target === 'paste' || $target === 'comment')
@if (($reviewToken ?? null) !== null && ($reviewEnvelope ?? null) !== null)
<h3>{{ __('admin.reports.review_title') }}</h3>
<div class="e2e-view" data-e2e-review>
<p class="notice notice-info" data-e2e-review-status role="status" aria-live="polite">[*] {{ __('admin.reports.review_text') }}</p>
<noscript><p class="notice notice-error">[!] {{ __('admin.reports.review_nojs') }}</p></noscript>
<div class="actions"><button type="button" class="linkish" data-e2e-review-open>[&nbsp;{{ __('admin.reports.review_open') }}&nbsp;]</button></div>
@if ($report->commentId === null)
<p><bdi data-e2e-review-title></bdi></p>
<p class="meta" data-e2e-review-meta></p>
<div class="code" dir="ltr"><table class="paste-code" id="e2e-review-code" hidden><tbody></tbody></table></div>
@else
<div class="comment-body" dir="auto" data-e2e-review-comment hidden></div>
@endif
</div>
<script type="application/json" id="doxland-review-token" nonce="{{ Vite::cspNonce() }}">{{ $reviewToken }}</script>
<script type="application/json" id="{{ $report->commentId === null ? 'doxland-review-envelope' : 'doxland-review-comment' }}" nonce="{{ Vite::cspNonce() }}">{{ $reviewEnvelope }}</script>
@elseif ($target === 'paste' && $paste !== null)
<h3>{{ __('admin.decide.preview') }}</h3>
@if ($paste->encrypted)
<p class="meta">{{ __('admin.decide.no_key') }}</p>
@elseif (($preview ?? null) !== null && $preview->content !== null)
<p class="hint">{{ __('admin.decide.preview_hint') }}</p>
<div class="code adm-preview" dir="ltr" tabindex="0" role="region" aria-label="{{ __('admin.decide.preview') }}">{{ App\View\CodeTable::render($preview->content) }}</div>
@else
<p class="meta">{{ __('admin.pastes.preview_none') }}</p>
@endif
@endif
@endif

@if ($open)
<form method="post" action="{{ route('admin.reports.resolve', ['uuid' => $report->id]) }}" class="pform adm-decide">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<fieldset class="adm-choices">
<legend><h3>{{ __('admin.decide.title') }}</h3></legend>
@foreach ($choices as $value => [$label, $hint])
<label class="adm-choice"><input type="radio" name="decision" value="{{ $value }}" required @checked($chosen === $value)><span><span class="adm-choice-name">{{ __($label) }}</span><span class="meta adm-choice-hint">{{ __($hint) }}</span></span></label>
@endforeach
@if ($target === 'user' && $reportUser !== null)
<p class="hint">{{ __('admin.decide.ban_hint') }} <a href="{{ route('admin.users.show', ['username' => $reportUser]) }}#ban">[&nbsp;{{ __('admin.decide.ban') }}&nbsp;]</a></p>
@endif
<x-field-error :messages="$errors->get('decision')" />
</fieldset>
<div class="fields">
<label for="decide-note">{{ __('admin.decide.note') }}</label>
<div class="ctl">
<input type="text" id="decide-note" name="note" maxlength="500" autocomplete="off" aria-describedby="decide-note-hint" value="{{ old('note') }}">
<span class="hint" id="decide-note-hint">{{ __('admin.decide.note_hint') }}</span>
</div>
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.decide.checked') }}</label></div>
<div class="after acts"><x-button primary>{{ __('admin.decide.submit') }}</x-button></div>
</div>
</form>
<details class="menu adm-other">
<summary aria-haspopup="true">[&nbsp;{{ __('admin.decide.more') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<ul class="menu-list">
<li><form method="post" action="{{ route('admin.reports.resolve', ['uuid' => $report->id]) }}">@csrf<input type="hidden" name="status" value="resolved"><input type="hidden" name="confirm" value="1"><button type="submit" class="linkish">{{ __('admin.decide.resolve_only') }}</button></form></li>
@if ($pasteAlive)
<li><a href="{{ route('admin.pastes.show', ['id' => $paste->id]) }}#moderate">{{ __('admin.decide.moderate') }}</a></li>
@endif
</ul>
</details>
@else
<p class="adm-closed">{{ __('admin.reports.columns.status') }}: <span>{{ __('admin.reports.statuses.'.$report->status) }}</span>@if ($report->resolvedAt !== null) <span class="meta">· {{ When::html($report->resolvedAt) }}</span>@endif @if (($report->resolutionNote ?? '') !== '')<span class="meta">· <bdi>{{ $report->resolutionNote }}</bdi></span>@endif</p>
@endif
<p class="actions"><a href="{{ route($open ? 'admin.reports' : 'admin.reports.status', $open ? [] : ['status' => $report->status]) }}">[&nbsp;{{ __('admin.reports.back.'.$report->status) }}&nbsp;]</a></p>
</div>
@endsection
