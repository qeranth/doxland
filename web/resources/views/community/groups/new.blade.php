@extends('layouts.site')

@section('title', __('community.groups.new_title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="panel cm-page dm-page" data-groups="new" data-me="{{ is_string($me ?? null) ? $me : '' }}" data-api="{{ url('/j/dm') }}">
<p class="dm-back"><a href="{{ url('/groups') }}">{{ __('community.groups.back') }}</a></p>
<h2>{{ __('community.groups.new_title') }}</h2>
@if (($tooNew ?? false) === true)
<x-notice type="info">{{ __('community.groups.too_new') }}</x-notice>
@endif
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
<form class="pform js-only" data-group-create>
<div class="fields">
<label for="group-name">{{ __('community.groups.name') }}</label>
<div class="ctl"><input type="text" id="group-name" required maxlength="64" autocomplete="off" autocorrect="off" spellcheck="false" dir="auto" data-group-field="name"></div>
<label for="group-topic">{{ __('community.groups.topic') }}</label>
<div class="ctl"><textarea id="group-topic" rows="3" maxlength="300" autocomplete="off" autocorrect="off" spellcheck="false" dir="auto" data-remaining data-group-field="topic"></textarea></div>
</div>
@include('community.groups.partials.picture', ['pictureShown' => 'add'])
<h3>{{ __('community.groups.add_friends') }}</h3>
<fieldset class="radios">
<legend class="sr-only">{{ __('community.groups.friends_picker') }}</legend>
@include('community.groups.partials.picker', ['pickerFriends' => $friends ?? [], 'pickerMode' => 'check', 'pickerEmpty' => __('community.groups.no_friends')])
</fieldset>
<div class="acts"><x-button :primary="true" disabled>{{ __('community.groups.create') }}</x-button><span class="status" role="status" aria-live="polite" data-group-status></span></div>
</form>
<p class="hint">{{ __('community.groups.e2e_note') }} <a class="nowrap" href="{{ url('/rules') }}">[&nbsp;{{ __('public.report.rules_link') }}&nbsp;]</a></p>
</div>
@endsection
