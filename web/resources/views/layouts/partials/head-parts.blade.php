@use('App\View\Banner')
<h1 class="sr-only">doxland</h1>
<a class="brand" href="{{ route('home') }}" aria-label="{{ __('common.nav.home_label') }}"><pre class="banner banner-sm" aria-hidden="true" dir="ltr">{{ Banner::small() }}</pre><pre class="banner banner-xs" aria-hidden="true" dir="ltr">{{ Banner::mini() }}</pre></a>
@if ($headVariant === 'full')
<pre class="banner banner-lg" aria-hidden="true" dir="ltr">{{ Banner::large() }}</pre>
<p class="tagline" data-tagline>{{ __('common.tagline') }}</p>
@endif
