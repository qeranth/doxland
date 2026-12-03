@extends('layouts.site')

@section('title', __('common.language.title'))

@section('content')
<div class="page">
<h2>{{ __('common.language.title') }}</h2>
<p>{{ __('common.language.intro') }}</p>
<p class="meta">{{ __('common.language.current') }} <bdi lang="{{ $current->lang }}" dir="{{ $current->dir }}">{{ $current->native }}</bdi></p>
<ul class="language-list">
@foreach ($locales as $locale)
@if ($locale->code === $current->code)<li class="current">@else<li>@endif<form method="post" action="{{ route('language') }}" data-nav="reload">@csrf<input type="hidden" name="locale" value="{{ $locale->code }}"><input type="hidden" name="return_to" value="{{ route('language.show', [], false) }}"><button type="submit" class="linkish" lang="{{ $locale->lang }}" dir="{{ $locale->dir }}" @if ($locale->code === $current->code) aria-current="true" @endif>[&nbsp;{{ $locale->native }}&nbsp;]</button></form> <span class="lang-code" dir="ltr" aria-hidden="true">{{ $locale->code }}</span></li>
@endforeach
</ul>
</div>
@endsection
