import { Route, Routes } from 'react-router-dom'
import Files from './pages/Files'
import Home from './pages/Home'
import Movies from './pages/Movies'
import Photos from './pages/Photos'
import Settings from './pages/Settings'

function App() {
  return (
    <Routes>
      <Route path="/" element={<Home />} />
      <Route path="/files" element={<Files />} />
      <Route path="/movies" element={<Movies />} />
      <Route path="/photos" element={<Photos />} />
      <Route path="/settings" element={<Settings />} />
    </Routes>
  )
}

export default App
