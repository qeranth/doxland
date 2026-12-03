@use('App\View\Groups')
@use('App\View\JsonScript')
@extends('layouts.site')
@php
    $groupView = Groups::from($group ?? null);
@endphp

@section('title', __('community.groups.settings'))
@section('robots', 'noindex, nofollow')

@section('modules', 'groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
@if ($groupView === null || ! $groupView->manager())
<x-empty :text="__('community.groups.deleted')" />
@else
<div class="panel cm-page dm-page" data-group data-gid="{{ $groupView->gid }}" data-family="{{ $groupView->family }}" data-role="{{ $groupView->role }}" data-epoch="{{ $groupView->epoch }}" data-state-version="{{ $groupView->stateVersion }}" data-me="{{ is_string($me ?? null) ? $me : '' }}" data-api="{{ url('/j/dm') }}" data-view="settings">
<p class="dm-back"><a href="{{ $groupView->url() }}">&lt;-&nbsp;<bdi data-group-name>{{ __('community.groups.untitled') }}</bdi></a></p>
<h2>{{ __('community.groups.settings') }}</h2>
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
<form class="pform js-only" data-group-edit>
<div class="fields">
<label for="group-name">{{ __('community.groups.name') }}</label>
<div class="ctl"><input type="text" id="group-name" required maxlength="64" autocomplete="off" autocorrect="off" spellcheck="false" dir="auto" data-group-field="name"></div>
<label for="group-topic">{{ __('community.groups.topic') }}</label>
<div class="ctl"><textarea id="group-topic" rows="3" maxlength="300" autocomplete="off" autocorrect="off" spellcheck="false" dir="auto" data-remaining data-group-field="topic"></textarea></div>
</div>
@include('community.groups.partials.picture', ['pictureShown' => 'change'])
<div class="acts"><x-button :primary="true" disabled>{{ __('community.groups.save') }}</x-button><span class="status" role="status" aria-live="polite" data-group-status></span></div>
</form>
<p class="hint">{{ __('community.groups.e2e_note') }}</p>
@if ($groupView->role === 'owner')
<h3 id="ownership">{{ __('community.groups.ownership') }}</h3>
<p class="meta">{{ __('community.groups.owner_leave') }}</p>
<div class="actions">
<a href="{{ $groupView->url('/members') }}">[&nbsp;{{ __('community.groups.transfer') }}&nbsp;]</a>
<button type="button" class="btn danger js-only" data-group-delete data-confirm="{{ __('community.groups.delete_confirm') }}">[&nbsp;{{ __('community.groups.delete') }}&nbsp;]</button>
</div>
@endif
<script type="application/json" id="doxland-group-words">{{ JsonScript::encode(Groups::words()) }}</script>
</div>
@endif
@endsection
