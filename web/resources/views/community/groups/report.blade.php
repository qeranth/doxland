@use('App\View\Groups')
@use('App\View\JsonScript')
@extends('layouts.site')
@php
    $groupView = Groups::from($group ?? null);
    $groupReasons = array_values(array_intersect(is_array($reasons ?? null) ? $reasons : Groups::REPORT_REASONS, Groups::REPORT_REASONS));
@endphp

@section('title', __('community.groups.report_title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="confirm dm-page">
<h2>{{ __('community.groups.report_title') }}</h2>
@if ($groupView === null)
<x-empty :text="__('community.groups.deleted')" />
@else
<p class="target grp-row"><span class="grp-av" aria-hidden="true" data-group-avatar></span><bdi data-group-name>{{ __('community.groups.untitled') }}</bdi></p>
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
<form class="form narrow js-only" data-group-report data-gid="{{ $groupView->gid }}" data-family="{{ $groupView->family }}" data-me="{{ is_string($me ?? null) ? $me : '' }}" data-api="{{ url('/j/dm') }}" data-action="{{ url('/groups/'.$groupView->gid.'/report') }}">
<fieldset class="dm-report-pick">
<legend>{{ __('community.groups.report_choose') }}</legend>
<label class="check"><input type="checkbox" data-group-report-state>{{ __('community.groups.report_state') }}</label>
<ol class="dm-thread dm-report-list" data-group-report-list data-user-content></ol>
</fieldset>
<fieldset class="radios">
<legend>{{ __('public.report.reason') }}</legend>
@foreach ($groupReasons as $groupReason)
<label class="check"><input type="radio" name="reason" value="{{ $groupReason }}" required @if ($loop->first) id="reason" @endif>{{ __('community.groups.report_reasons.'.$groupReason) }}</label>
@endforeach
</fieldset>
<div class="field">
<label for="group-note">{{ __('community.groups.report_note') }}</label>
<textarea id="group-note" name="note" rows="4" maxlength="500" data-remaining></textarea>
</div>
<p class="hint">{{ __('community.groups.report_proof') }} <a class="nowrap" href="{{ url('/rules') }}">[&nbsp;{{ __('public.report.rules_link') }}&nbsp;]</a></p>
<div class="submit"><x-button :primary="true" disabled>{{ __('community.groups.report_send') }}</x-button><span class="status" data-form-status aria-live="polite"></span></div>
</form>
<script type="application/json" id="doxland-group-words">{{ JsonScript::encode(Groups::words()) }}</script>
@endif
</div>
@endsection
