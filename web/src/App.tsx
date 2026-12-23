import {Console} from './Console'

export function App() {
  return <Console remote={location.protocol === 'https:'}/>
}
