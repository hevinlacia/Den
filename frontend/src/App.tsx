import { Route, Routes } from 'react-router-dom'
import Files from './pages/Files'
import Home from './pages/Home'
import Movies from './pages/Movies'

function App() {
  return (
    <Routes>
      <Route path="/" element={<Home />} />
      <Route path="/files" element={<Files />} />
      <Route path="/movies" element={<Movies />} />
    </Routes>
  )
}

export default App
