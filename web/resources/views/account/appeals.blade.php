@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('account.appeals.title'))

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'appeals'])
@include('account.partials.pastes-tabs', ['current' => 'appeals'])
<p class="hint">{{ __('account.appeals.text') }}</p>
@if ($appeals === [])
<x-empty :text="__('account.appeals.none')" />
@else
<ol class="acct-plist" aria-label="{{ __('account.appeals.title') }}">
@foreach ($appeals as $appeal)
@php
    $appealed = $appeal->paste ?? null;
    $state = in_array($appeal->status, ['open', 'granted', 'denied', 'closed'], true) ? $appeal->status : 'closed';
    $title = $appealed !== null ? Format::title($appealed) : '';
@endphp
<li>
<p class="acct-ptitle">@if ($appealed !== null && in_array($appealed->status, ['active', 'hidden'], true))<a href="{{ route('paste.show', ['id' => $appealed->id]) }}">@if ($title === '')<span class="meta">{{ __('account.pastes.untitled') }}</span>@else<bdi dir="auto">{{ $title }}</bdi>@endif</a>@elseif ($title !== '')<bdi dir="auto">{{ $title }}</bdi>@else<code class="meta">{{ $appeal->pasteId }}</code>@endif</p>
<p class="acct-pmeta">{{ __('account.appeals.against.'.($appeal->against === 'removed' ? 'removed' : 'hidden')) }} · {{ Format::rich('account.appeals.asked', ['when' => When::html($appeal->createdAt)]) }} · <span @class(['tag-danger' => $state === 'denied', 'notice-ok' => $state === 'granted'])>{{ __('account.appeals.statuses.'.$state) }}</span>@if ($appeal->decidedAt !== null) · {{ Format::rich('account.appeals.answered', ['when' => When::html($appeal->decidedAt)]) }}@endif</p>
@if (($appeal->decisionNote ?? '') !== '')
<p class="acct-pnote pre-wrap" dir="auto"><bdi>{{ $appeal->decisionNote }}</bdi></p>
@endif
</li>
@endforeach
</ol>
@endif
<x-pager :next="$next" :first="$first ? null : route('account.appeals')" />
<p class="hint">{{ Format::rich('account.appeals.hint') }}</p>
</div>
@endsection
