@use('App\View\Format')
@use('App\View\When')
@use('Illuminate\Support\HtmlString')
@extends('layouts.site')

@section('title', __('account.sessions.title'))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'sessions'])
<h3>{{ __('account.sessions.title') }}</h3>
<p class="hint">{{ __('account.sessions.text') }}</p>
@if ($errors->has('session'))
<x-notice type="error">{{ $errors->first('session') }}</x-notice>
@endif
@if ($sessions === [])
<x-empty :text="__('account.sessions.none')" />
@else
<ul class="acct-rows" aria-label="{{ __('account.sessions.title') }}">
@foreach ($sessions as $session)
@php
    $current = $session->id === $currentId;
    $agent = $session->device !== '' ? $session->device : __('account.sessions.unknown_agent');
@endphp
<li @class(['acct-line', 'acct-current' => $current])><span>{{ Format::rich('account.sessions.line', ['device' => new HtmlString('<bdi>'.e($agent).'</bdi>'), 'since' => When::html($session->createdAt), 'last' => When::html($session->lastSeenAt)]) }}@if ($current) · <strong>{{ __('account.sessions.this') }}</strong>@endif</span>
@unless ($current)
<form method="post" action="{{ route('account.sessions.revoke', ['uuid' => $session->id]) }}" class="inline-act">@csrf<button type="submit" class="linkish" aria-label="{{ __('account.sessions.revoke_label', ['device' => $agent]) }}" data-confirm="{{ __('account.sessions.revoke_confirm', ['agent' => $agent]) }}">[&nbsp;{{ __('account.sessions.revoke') }}&nbsp;]</button></form>
@endunless
</li>
@endforeach
</ul>
@endif
<fieldset class="zone zone-danger">
<legend><h3>{{ __('account.sessions.sign_out_title') }}</h3></legend>
<p class="hint">{{ __('account.sessions.sign_out_hint') }}</p>
<div class="acts">
<form method="post" action="{{ route('account.sessions.revoke_others') }}" class="inline-act">@csrf<x-button danger data-confirm="{{ __('account.sessions.revoke_others_confirm') }}">{{ __('account.sessions.revoke_others') }}</x-button></form>
<form method="post" action="{{ route('account.sessions.revoke_all') }}" class="inline-act" data-clear-drafts>@csrf<x-button danger data-confirm="{{ __('account.sessions.revoke_all_confirm') }}">{{ __('account.sessions.revoke_all') }}</x-button></form>
</div>
</fieldset>
</div>
@endsection
