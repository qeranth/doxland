@extends('layouts.site')

@section('title', __('public.onion.title'))

@section('content')
<div class="page">
<h2>{{ __('public.onion.title') }}</h2>
<p class="lead">{{ __('public.onion.intro') }}</p>
<p><code class="wrap-any" id="onion-address" dir="ltr">{{ $onionHost }}</code></p>
<p class="acts"><button type="button" class="linkish" data-copy="#onion-address" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('public.actions.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button>@if (! $viaOnion) <a href="{{ $onionUrl }}">[&nbsp;{{ __('public.onion.open') }}&nbsp;]</a>@endif</p>
@if ($viaOnion)
<x-notice type="ok">{{ __('public.onion.here') }}</x-notice>
@endif
<h3>{{ __('public.onion.how_title') }}</h3>
<ul>
@foreach (__('public.onion.how', ['clear' => $clearHost]) as $line)
<li>{{ $line }}</li>
@endforeach
</ul>
<h3>{{ __('public.onion.check_title') }}</h3>
<ul>
@foreach (__('public.onion.check', ['clear' => $clearHost]) as $line)
<li>{{ $line }}</li>
@endforeach
</ul>
<p><a href="{{ route('verify') }}">[&nbsp;{{ __('common.footer.verify') }}&nbsp;]</a></p>
<h3>{{ __('public.onion.rules_title') }}</h3>
<p>{{ __('public.onion.rules_text') }}</p>
<p><a href="{{ url('/rules') }}">[&nbsp;{{ __('common.footer.rules') }}&nbsp;]</a></p>
<h3>{{ __('public.onion.notes_title') }}</h3>
<ul>
@foreach (__('public.onion.notes', ['clear' => $clearHost]) as $line)
<li>{{ $line }}</li>
@endforeach
</ul>
</div>
@endsection
