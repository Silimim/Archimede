import { mount } from 'svelte';
import App from './App.svelte';
import './lib/glass/fonts.css';
import './lib/glass/tokens.css';

const target = document.getElementById('app');
if (!target) {
  throw new Error('Elemento #app mancante in index.html');
}

export default mount(App, { target });
