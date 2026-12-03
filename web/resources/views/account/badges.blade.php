@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\Badges')
@extends('layouts.site')

@section('title', __('community.badges.title'))

@php
    $earned = [];
    foreach ($badges as $badge) {
        $code = Badges::known($badge->badge);
        if ($code !== null) {
            $earned[$code] = $badge;
        }
    }
    $missing = array_values(array_filter(Badges::ALL, static fn (string $code): bool => ! array_key_exists($code, $earned)));
@endphp

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'badges'])
<h3>{{ __('community.badges.title') }}</h3>
@if ($earned === [])
<x-empty :text="__('community.badges.none_yet')" />
@else
<ul class="cm-badges">
@foreach ($earned as $code => $badge)
<li><x-badge :code="$code" :times="$badge->times" /> <span class="meta">{{ __('community.badges.'.$code.'.rule') }} · {{ Format::rich('community.badges.earned', ['when' => When::html($badge->earnedAt)]) }}</span></li>
@endforeach
</ul>
@endif
@if ($missing !== [])
<h3>{{ __('community.badges.others') }}</h3>
<ul class="cm-badges cm-badges-missing">
@foreach ($missing as $code)
<li><x-badge :code="$code" /> <span class="meta">{{ __('community.badges.'.$code.'.rule') }}</span></li>
@endforeach
</ul>
@endif
</div>
@endsection
