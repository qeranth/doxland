@extends('layouts.site')

@section('title', $errorTitle)
@section('robots', 'noindex, nofollow')

@section('content')
<div class="err-pic" aria-hidden="true">
<pre class="err-figure" dir="ltr">{{ $errorFigure }}</pre>
<pre class="err-art" dir="ltr">{{ $errorArt }}</pre>
</div>
<div class="err-text">
<h2>{{ $errorTitle }}</h2>
<p>{{ $errorText }}</p>
@if (($errorAppeal ?? null) !== null)
<p>{{ __('common.errors.appeal') }} <a href="{{ $errorAppeal }}">[&nbsp;{{ __('common.errors.appeal_link') }}&nbsp;]</a></p>
@endif
@if (count($ways) > 1)
<p class="meta">{{ __('common.errors.ways') }}</p>
@endif
<p class="ways">@foreach ($ways as $way)<a href="{{ $way['url'] }}">[&nbsp;{{ $way['label'] }}&nbsp;]</a> @endforeach</p>
<p class="err-code">{{ __('common.errors.code', ['code' => $errorStatus]) }}</p>
</div>
@endsection
