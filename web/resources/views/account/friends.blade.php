@extends('layouts.site')
@php
    $friendsSettings = [
        'requests' => in_array(data_get($settings ?? null, 'requests'), ['everyone', 'following', 'nobody'], true) ? data_get($settings, 'requests') : 'everyone',
        'list' => in_array(data_get($settings ?? null, 'list'), ['me', 'friends', 'everyone'], true) ? data_get($settings, 'list') : 'me',
        'group_adds' => data_get($settings ?? null, 'group_adds') === false ? 'off' : 'on',
    ];
    $friendsGroups = [
        'requests' => ['legend' => __('account.friends.requests'), 'choices' => ['everyone' => __('account.friends.requests_everyone'), 'following' => __('account.friends.requests_following'), 'nobody' => __('account.friends.requests_nobody')]],
        'list' => ['legend' => __('account.friends.list'), 'choices' => ['me' => __('account.friends.list_me'), 'friends' => __('account.friends.list_friends'), 'everyone' => __('account.friends.list_everyone')]],
        'group_adds' => ['legend' => __('account.friends.adds'), 'choices' => ['on' => __('account.friends.adds_on'), 'off' => __('account.friends.adds_off')]],
    ];
@endphp

@section('title', __('account.friends.title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'friends'])
<h3>{{ __('account.friends.title') }}</h3>
<form method="post" action="{{ url('/account/friends') }}" class="pform">
@csrf
@foreach ($friendsGroups as $friendsField => $friendsGroup)
<fieldset class="who radios-cards" @if ($errors->has($friendsField)) aria-describedby="{{ $friendsField }}-error" @endif>
<legend>{{ $friendsGroup['legend'] }}</legend>
<div class="cards">
@foreach ($friendsGroup['choices'] as $friendsValue => $friendsName)
<label class="card"><input type="radio" name="{{ $friendsField }}" value="{{ $friendsValue }}" @checked($friendsSettings[$friendsField] === $friendsValue) @if ($loop->first) id="{{ $friendsField }}" @endif><span class="card-name">{{ $friendsName }}</span></label>
@endforeach
</div>
<x-field-error :id="$friendsField.'-error'" :messages="$errors->get($friendsField)" />
</fieldset>
@endforeach
<div class="acts"><x-button :primary="true">{{ __('account.friends.save') }}</x-button></div>
</form>
</div>
@endsection
